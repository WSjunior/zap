//! A API da conta sem sessão: o estado da conexão, os eventos e os pedidos de QR code e de
//! código. As outras rotas respondem 412 até a conta conectar.

use std::sync::Arc;

use axum::http::StatusCode;
use axum::response::Response;
use tokio::sync::oneshot;

use zap_api::{CorpoTelefone, EstadoConexao, StatusConexao};
use zap_motor_contrato::ErroMotor;

use super::{Rota, Saida, rota};
use crate::conexao::{Conexao, PedidoConexao};
use crate::servidor::erros;
use crate::servidor::pedido::Pedido;
use crate::servidor::sse;

/// Quantos dígitos tem um telefone com o código do país (a E.164 vai até 15).
const DIGITOS: std::ops::RangeInclusive<usize> = 10..=15;

/// As rotas que valem sem sessão.
pub(crate) const ROTAS_CONEXAO: &[Rota<Conexao>] = &[
    rota!(Get "/status", status),
    rota!(Get "/eventos", eventos),
    rota!(Get "/api/eventos", eventos),
    rota!(Get "/api/estado", estado),
    rota!(Post "/api/pareamento/qr", qr),
    rota!(Post "/api/pareamento/codigo", codigo),
    rota!(Post "/api/desconectar", sem_sessao),
];

/// A resposta das rotas que precisam da conta conectada. É 4xx, fora o 409: quem mandava uma
/// mensagem sabe que ela não saiu.
pub(crate) fn sem_conta() -> Response {
    erros::falhar(
        StatusCode::PRECONDITION_FAILED,
        "a conta não está conectada ao WhatsApp; abra a janela do zap para conectar",
    )
}

async fn status(_conexao: Arc<Conexao>, _pedido: Pedido) -> Saida {
    Ok(erros::json_socket(
        StatusCode::OK,
        &StatusConexao::default(),
    ))
}

async fn eventos(conexao: Arc<Conexao>, _pedido: Pedido) -> Saida {
    Ok(sse::fluxo(conexao.eventos(), None))
}

async fn estado(conexao: Arc<Conexao>, _pedido: Pedido) -> Saida {
    Ok(erros::json(
        StatusCode::OK,
        &EstadoConexao {
            pareamento: Some(conexao.estado()),
            ..EstadoConexao::default()
        },
    ))
}

/// `POST /api/desconectar` sem sessão: não há o que desconectar.
async fn sem_sessao(_conexao: Arc<Conexao>, _pedido: Pedido) -> Saida {
    Err(erros::falhar(
        StatusCode::CONFLICT,
        "a conta não tem sessão para desconectar",
    ))
}

/// `POST /api/pareamento/qr`: o QR code chega depois, pelo evento `pareamento`.
async fn qr(conexao: Arc<Conexao>, _pedido: Pedido) -> Saida {
    if conexao.pedir(PedidoConexao::Qr).await {
        Ok(erros::ok())
    } else {
        Err(encerrando())
    }
}

/// `POST /api/pareamento/codigo` com `{"telefone"}`: responde o código quando o WhatsApp o gera.
async fn codigo(conexao: Arc<Conexao>, pedido: Pedido) -> Saida {
    let corpo: CorpoTelefone = pedido.json().await?;
    let telefone: String = corpo
        .telefone
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    if !DIGITOS.contains(&telefone.len()) {
        return Err(erros::falhar(
            StatusCode::BAD_REQUEST,
            "Número incompleto. Confira o código do país e o DDD.",
        ));
    }
    let (resposta, gerado) = oneshot::channel();
    if !conexao
        .pedir(PedidoConexao::Codigo { telefone, resposta })
        .await
    {
        return Err(encerrando());
    }
    match gerado.await {
        Ok(Ok(codigo)) => Ok(erros::json(StatusCode::OK, &codigo)),
        Ok(Err(erro)) => Err(falha_do_codigo(&erro)),
        Err(_) => Err(encerrando()),
    }
}

/// A falha do pedido de código, com o que fazer. O WhatsApp responde "bad-request" tanto ao número
/// errado quanto ao excesso de pedidos, então o texto cobre os dois.
fn falha_do_codigo(erro: &ErroMotor) -> Response {
    log::warn!("código de pareamento não gerado: {erro}");
    match erro {
        ErroMotor::Desconectado | ErroMotor::PrazoEsgotado => erros::falhar(
            StatusCode::BAD_GATEWAY,
            "Sem resposta do WhatsApp. Confira a internet e tente de novo.",
        ),
        ErroMotor::PedidoInvalido(_) => erros::falhar(
            StatusCode::BAD_REQUEST,
            "O WhatsApp não aceitou este número. Confira e tente de novo.",
        ),
        _ => erros::falhar(
            StatusCode::BAD_GATEWAY,
            "O WhatsApp recusou o pedido. Confira o número, espere alguns minutos ou use o QR code.",
        ),
    }
}

fn encerrando() -> Response {
    erros::falhar(
        StatusCode::SERVICE_UNAVAILABLE,
        "a conexão já terminou; tente de novo em alguns segundos",
    )
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::body::Body;
    use axum::http::Request;
    use serde_json::{Value, json};
    use tokio::sync::mpsc;
    use tower::ServiceExt as _;

    use zap_api::CodigoPareamento;

    use super::*;
    use crate::servidor::Servidor;

    fn montar(desconectada: bool) -> (Conexao, mpsc::Receiver<PedidoConexao>, Router) {
        let (conexao, pedidos) = Conexao::nova(desconectada);
        let roteador = Servidor::de_conexao(conexao.clone()).roteador();
        (conexao, pedidos, roteador)
    }

    async fn pedir(roteador: &Router, metodo: &str, rota: &str, corpo: &str) -> (u16, Value) {
        let pedido = Request::builder()
            .method(metodo)
            .uri(rota)
            .body(Body::from(corpo.to_owned()))
            .expect("pedido");
        let resposta = roteador.clone().oneshot(pedido).await.expect("resposta");
        let status = resposta.status().as_u16();
        let corpo = axum::body::to_bytes(resposta.into_body(), 1 << 20)
            .await
            .expect("corpo");
        (status, serde_json::from_slice(&corpo).expect("JSON"))
    }

    #[tokio::test]
    async fn estado_traz_a_conexao_em_andamento() {
        let (conexao, _pedidos, roteador) = montar(true);
        conexao.mudar(|e| e.qr = "2@abc".to_owned());

        let (status, corpo) = pedir(&roteador, "GET", "/api/estado", "").await;

        assert_eq!(status, 200);
        assert_eq!(corpo["conectado"], json!(false));
        assert_eq!(
            corpo["pareamento"],
            json!({"qr": "2@abc", "qrVencido": false, "codigo": null, "confirmado": false,
                "desconectada": true, "erro": ""})
        );
        assert_eq!(
            pedir(&roteador, "GET", "/status", "").await,
            (
                200,
                json!({"conectado": false, "sincronizado": false, "jid": "", "lid": ""})
            )
        );
    }

    #[tokio::test]
    async fn envio_sem_conta_responde_que_nao_saiu() {
        let (_conexao, _pedidos, roteador) = montar(false);
        for (metodo, rota) in [
            ("POST", "/enviar"),
            ("POST", "/api/conversas/1@g.us/mensagens"),
            ("GET", "/api/conversas"),
        ] {
            let (status, corpo) = pedir(&roteador, metodo, rota, "{}").await;
            assert_eq!(status, 412, "{rota}");
            assert!(corpo["erro"].is_string(), "{corpo}");
        }
    }

    #[tokio::test]
    async fn codigo_vai_com_o_telefone_so_em_digitos() {
        let (_conexao, mut pedidos, roteador) = montar(false);
        let servico = async {
            let Some(PedidoConexao::Codigo { telefone, resposta }) = pedidos.recv().await else {
                panic!("esperava o pedido de código");
            };
            resposta
                .send(Ok(CodigoPareamento {
                    codigo: "ABCD1234".to_owned(),
                    telefone,
                    valido_ate: 180,
                }))
                .expect("a rota espera");
        };
        let (resposta, ()) = tokio::join!(
            pedir(
                &roteador,
                "POST",
                "/api/pareamento/codigo",
                r#"{"telefone":"+55 11 90000-0000"}"#
            ),
            servico
        );
        assert_eq!(
            resposta,
            (
                200,
                json!({"codigo": "ABCD1234", "telefone": "5511900000000", "validoAte": 180})
            )
        );
    }

    #[tokio::test]
    async fn telefone_incompleto_nao_chega_ao_whatsapp() {
        let (_conexao, mut pedidos, roteador) = montar(false);
        let (status, _) = pedir(
            &roteador,
            "POST",
            "/api/pareamento/codigo",
            r#"{"telefone":"+55 9000"}"#,
        )
        .await;
        assert_eq!(status, 400);
        assert!(pedidos.try_recv().is_err(), "nenhum pedido sai");
    }

    #[tokio::test]
    async fn mudanca_chega_a_quem_escuta_e_encerrar_fecha_o_fluxo() {
        let (conexao, _pedidos, _roteador) = montar(false);
        let mut escuta = conexao.eventos().assinar(4);
        conexao.mudar(|e| e.confirmado = true);
        conexao.mudar(|e| e.confirmado = true);
        conexao.encerrar();

        let evento = escuta.receber().await;
        let Some(zap_api::Evento::Pareamento(estado)) = evento.as_deref() else {
            panic!("esperava o estado: {evento:?}");
        };
        assert!(estado.confirmado);
        assert!(escuta.receber().await.is_none(), "o fluxo fecha");
    }
}
