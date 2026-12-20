//! Respostas da API: o JSON das rotas `/api/*`, o das rotas do socket, o `{"erro": ...}`, o texto
//! puro com status, o status de cada falha de ação e o corpo de arquivo servido em pedaços.

use axum::body::{Body, Bytes};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use serde::Serialize;
use tokio::io::AsyncReadExt as _;

use zap_api::{Erro, RespostaOk};

use crate::acoes::ErroAcao;
use crate::fotos::ErroFoto;

/// O `Content-Type` do JSON das rotas `/api/*`.
const JSON_API: &str = "application/json; charset=utf-8";

/// O `Content-Type` do JSON das rotas do socket de antes (`/enviar`, `/status`...).
const JSON_SOCKET: &str = "application/json";

/// O tamanho de cada pedaço do arquivo servido.
const PEDACO: usize = 64 * 1024;

/// JSON de uma rota `/api/*`, sem cache.
pub(crate) fn json<T: Serialize + ?Sized>(status: StatusCode, valor: &T) -> Response {
    let mut resposta = com_json(status, valor, JSON_API);
    resposta
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resposta
}

/// JSON de uma rota do socket de antes, sem o `charset` no `Content-Type`.
pub(crate) fn json_socket<T: Serialize + ?Sized>(status: StatusCode, valor: &T) -> Response {
    com_json(status, valor, JSON_SOCKET)
}

/// `{"erro": mensagem}` de uma rota `/api/*`.
pub(crate) fn falhar(status: StatusCode, mensagem: impl Into<String>) -> Response {
    json(
        status,
        &Erro {
            erro: mensagem.into(),
        },
    )
}

/// `{"erro": mensagem}` de uma rota do socket de antes.
pub(crate) fn falhar_socket(status: StatusCode, mensagem: impl Into<String>) -> Response {
    json_socket(
        status,
        &Erro {
            erro: mensagem.into(),
        },
    )
}

/// `{"ok": true}`.
pub(crate) fn ok() -> Response {
    json(StatusCode::OK, &RespostaOk { ok: true })
}

/// `{"ok": true}` com sucesso, ou a falha da ação.
pub(crate) fn ok_ou_falha(resultado: Result<(), ErroAcao>) -> Response {
    match resultado {
        Ok(()) => ok(),
        Err(erro) => falha_da_acao(&erro),
    }
}

/// O valor com sucesso, ou a falha da ação.
pub(crate) fn valor_ou_falha<T: Serialize>(resultado: Result<T, ErroAcao>) -> Response {
    match resultado {
        Ok(valor) => json(StatusCode::OK, &valor),
        Err(erro) => falha_da_acao(&erro),
    }
}

/// A falha de uma ação em `{"erro": ...}`, com o status de [`status_da_acao`]. As falhas 5xx vão
/// para o log.
pub(crate) fn falha_da_acao(erro: &ErroAcao) -> Response {
    let status = status_da_acao(erro);
    if status.is_server_error() {
        log::warn!("ação da interface falhou: {erro}");
    }
    falhar(status, erro.to_string())
}

/// O status HTTP da falha de uma ação, pela variante do [`ErroAcao`]: recusa antes de enviar em
/// 4xx (limite de fixadas e modo anônimo em 409, só as minhas em 403, validação em 400), falha
/// depois de o pedido sair em 5xx e a decisão de interação que pode ter saído em 409. O `zap-sock`
/// depende disso para saber se um envio com certeza não saiu.
pub(crate) fn status_da_acao(erro: &ErroAcao) -> StatusCode {
    match erro {
        ErroAcao::Invalido(_) | ErroAcao::Recusado(_) => StatusCode::BAD_REQUEST,
        ErroAcao::Proibido(_) => StatusCode::FORBIDDEN,
        ErroAcao::NaoEncontrado(_) => StatusCode::NOT_FOUND,
        ErroAcao::Conflito(_) | ErroAcao::InteracaoIncerta(_) => StatusCode::CONFLICT,
        ErroAcao::Disco(_) => StatusCode::INTERNAL_SERVER_ERROR,
        ErroAcao::SemConexao(_)
        | ErroAcao::Motor(_)
        | ErroAcao::Upload(_)
        | ErroAcao::Prazo(_)
        | ErroAcao::EnvioIncerto(_)
        | ErroAcao::Servico(_) => StatusCode::BAD_GATEWAY,
    }
}

/// A falha da troca ou da remoção de uma foto de grupo ou de perfil: perfil inválido, conversa que
/// não é grupo e JID inválido em 400, imagem grande em 413 e o resto em 502.
pub(crate) fn falha_da_foto(erro: &ErroFoto) -> Response {
    let status = match erro {
        ErroFoto::PerfilInvalido(_) | ErroFoto::NaoEGrupo | ErroFoto::JidInvalido(_) => {
            StatusCode::BAD_REQUEST
        }
        ErroFoto::ImagemGrande => StatusCode::PAYLOAD_TOO_LARGE,
        _ => StatusCode::BAD_GATEWAY,
    };
    if status.is_server_error() {
        log::warn!("ação da interface falhou: {erro}");
    }
    falhar(status, erro.to_string())
}

/// Texto puro com o status: `text/plain`, `nosniff` e a mensagem com quebra de linha.
pub(crate) fn texto(status: StatusCode, mensagem: &str) -> Response {
    let mut resposta = Response::new(Body::from(format!("{mensagem}\n")));
    *resposta.status_mut() = status;
    let cabecalhos = resposta.headers_mut();
    cabecalhos.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    cabecalhos.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    resposta
}

/// A resposta 404 do caminho sem rota, em texto puro.
pub(crate) fn nao_encontrado() -> Response {
    texto(StatusCode::NOT_FOUND, "404 page not found")
}

/// Só o status, sem corpo.
pub(crate) fn so_status(status: StatusCode) -> Response {
    let mut resposta = Response::new(Body::empty());
    *resposta.status_mut() = status;
    resposta
}

/// Os `quantos` bytes seguintes do arquivo, lidos em pedaços enquanto a resposta sai.
pub(crate) fn corpo_do_arquivo(arquivo: tokio::fs::File, quantos: u64) -> Body {
    let fluxo =
        futures_util::stream::unfold((arquivo, quantos), |(mut arquivo, restante)| async move {
            if restante == 0 {
                return None;
            }
            let mut pedaco = vec![0; usize::try_from(restante).map_or(PEDACO, |n| n.min(PEDACO))];
            match arquivo.read(&mut pedaco).await {
                Ok(0) => None,
                Ok(lidos) => {
                    pedaco.truncate(lidos);
                    let lidos = u64::try_from(lidos).unwrap_or(restante);
                    Some((
                        Ok(Bytes::from(pedaco)),
                        (arquivo, restante.saturating_sub(lidos)),
                    ))
                }
                Err(erro) => Some((Err(erro), (arquivo, 0))),
            }
        });
    Body::from_stream(fluxo)
}

/// O JSON com quebra de linha no fim.
fn com_json<T: Serialize + ?Sized>(status: StatusCode, valor: &T, tipo: &'static str) -> Response {
    let (status, corpo) = match serde_json::to_vec(valor) {
        Ok(mut corpo) => {
            corpo.push(b'\n');
            (status, corpo)
        }
        Err(erro) => {
            log::error!("resposta sem JSON: {erro}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                b"{\"erro\":\"resposta sem JSON\"}\n".to_vec(),
            )
        }
    };
    let mut resposta = Response::new(Body::from(corpo));
    *resposta.status_mut() = status;
    resposta
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(tipo));
    resposta
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use zap_motor_contrato::ErroMotor;

    use super::*;

    #[test]
    fn rota_mapa_de_erros_separa_recusa_falha_e_interacao_incerta() {
        let casos = [
            (ErroAcao::Invalido("x".into()), 400),
            (ErroAcao::Recusado(ErroMotor::NumeroSemWhatsApp), 400),
            (
                ErroAcao::from(ErroMotor::EnvioRecusado("463".to_owned())),
                400,
            ),
            (ErroAcao::Proibido("x".into()), 403),
            (ErroAcao::NaoEncontrado("x".into()), 404),
            (ErroAcao::Conflito("x".into()), 409),
            (ErroAcao::InteracaoIncerta("x".into()), 409),
            (ErroAcao::Disco(std::io::Error::other("x")), 500),
            (ErroAcao::SemConexao(Duration::from_secs(60)), 502),
            (ErroAcao::Motor(ErroMotor::Desconectado), 502),
            (ErroAcao::Upload(ErroMotor::Desconectado), 502),
            (ErroAcao::Prazo(Duration::from_secs(45)), 502),
            (
                ErroAcao::EnvioIncerto("enviada a 1 de 2; confira antes de repetir".into()),
                502,
            ),
        ];
        for (erro, status) in casos {
            assert_eq!(status_da_acao(&erro).as_u16(), status, "{erro:?}");
        }
    }

    #[test]
    fn rota_mapa_de_erros_da_foto() {
        let casos = [
            (ErroFoto::PerfilInvalido("x".into()), 400),
            (ErroFoto::ImagemGrande, 413),
            (ErroFoto::NaoEGrupo, 400),
            (ErroFoto::Motor(ErroMotor::Desconectado), 502),
        ];
        for (erro, status) in casos {
            assert_eq!(falha_da_foto(&erro).status().as_u16(), status, "{erro:?}");
        }
    }
}
