//! As rotas `/chamadas/*` do socket: atender, recusar, desligar, mudo, a transcrição e, na conta
//! de pessoa, ligar e a câmera.

use std::sync::Arc;

use axum::http::StatusCode;
use serde::de::DeserializeOwned;

use zap_api::{CorpoAtender, CorpoCamera, CorpoChamada, CorpoLigar, CorpoMudo, TranscricaoChamada};
use zap_historico::ErroHistorico;

use super::{Chamadas, ErroChamada};
use crate::ErroServico;
use crate::servidor::erros::{falhar_socket, json_socket, ok};
use crate::servidor::pedido::{LIMITE_JSON, Pedido, ler_json};
use crate::servidor::{Rota, Saida, rota};

/// As rotas das chamadas, em toda conta conectada.
pub(crate) const ROTAS_CHAMADAS: &[Rota<Chamadas>] = &[
    rota!(Post "/chamadas/atender", atender),
    rota!(Post "/chamadas/recusar", recusar),
    rota!(Post "/chamadas/desligar", desligar),
    rota!(Post "/chamadas/mudo", mudo),
    rota!(Get "/chamadas/transcricao", transcricao),
];

/// As rotas só das contas de pessoa: a de agente liga pelo `/agente/ligar` e não tem vídeo.
pub(crate) const ROTAS_DE_PESSOA: &[Rota<Chamadas>] = &[
    rota!(Post "/chamadas/ligar", ligar),
    rota!(Post "/chamadas/camera", camera),
];

/// `POST /chamadas/atender` com `{id, camera}`.
async fn atender(chamadas: Arc<Chamadas>, pedido: Pedido) -> Saida {
    let CorpoAtender { id, camera } = corpo(pedido).await?;
    chamadas.atender_com(&id, camera).await.map_err(falha)?;
    Ok(ok())
}

/// `POST /chamadas/recusar` com `{id}`.
async fn recusar(chamadas: Arc<Chamadas>, pedido: Pedido) -> Saida {
    let CorpoChamada { id } = corpo(pedido).await?;
    chamadas.recusar(&id).await.map_err(falha)?;
    Ok(ok())
}

/// `POST /chamadas/desligar`.
async fn desligar(chamadas: Arc<Chamadas>, _pedido: Pedido) -> Saida {
    chamadas.desligar().await.map_err(falha)?;
    Ok(ok())
}

/// `POST /chamadas/mudo` com `{mudo}`.
async fn mudo(chamadas: Arc<Chamadas>, pedido: Pedido) -> Saida {
    let CorpoMudo { mudo } = corpo(pedido).await?;
    chamadas.mudo(mudo).await.map_err(falha)?;
    Ok(ok())
}

/// `GET /chamadas/transcricao?id=`: as falas da chamada `id`; 404 quando ela não está no
/// histórico.
async fn transcricao(chamadas: Arc<Chamadas>, pedido: Pedido) -> Saida {
    let id = pedido.consulta("id");
    if id.is_empty() {
        return Err(falhar_socket(StatusCode::BAD_REQUEST, "pedido inválido"));
    }
    let itens = chamadas.transcricao(id).await.map_err(|erro| match erro {
        ErroServico::Historico(ErroHistorico::NaoEncontrado) => {
            falhar_socket(StatusCode::NOT_FOUND, "chamada desconhecida")
        }
        outro => falhar_socket(StatusCode::SERVICE_UNAVAILABLE, outro.to_string()),
    })?;
    Ok(json_socket(StatusCode::OK, &TranscricaoChamada { itens }))
}

/// `POST /chamadas/ligar` com `{para, video}`: volta com o `{id}` assim que a oferta sai.
async fn ligar(chamadas: Arc<Chamadas>, pedido: Pedido) -> Saida {
    let CorpoLigar { para, video } = corpo(pedido).await?;
    let ligacao = chamadas.ligar_com(&para, video).await.map_err(falha)?;
    Ok(json_socket(
        StatusCode::OK,
        &CorpoChamada { id: ligacao.id },
    ))
}

/// `POST /chamadas/camera` com `{ligada}`.
async fn camera(chamadas: Arc<Chamadas>, pedido: Pedido) -> Saida {
    let CorpoCamera { ligada } = corpo(pedido).await?;
    chamadas.camera(ligada).await.map_err(falha)?;
    Ok(ok())
}

/// O corpo JSON; qualquer falha é 400 "pedido inválido".
async fn corpo<T: DeserializeOwned>(pedido: Pedido) -> Result<T, axum::response::Response> {
    let invalido = || falhar_socket(StatusCode::BAD_REQUEST, "pedido inválido");
    let bytes = pedido.bytes(LIMITE_JSON).await.map_err(|_| invalido())?;
    ler_json(&bytes).map_err(|_| invalido())
}

/// O status de cada falha: o estado da chamada em 409, o pedido em 400, a falta de áudio em 503
/// e o motor em 502.
fn falha(erro: ErroChamada) -> axum::response::Response {
    let status = match &erro {
        ErroChamada::NaoTocando(_) | ErroChamada::SemChamada | ErroChamada::Ocupado => {
            StatusCode::CONFLICT
        }
        ErroChamada::Invalido(_) => StatusCode::BAD_REQUEST,
        ErroChamada::SemAudio(_) | ErroChamada::Encerrando => StatusCode::SERVICE_UNAVAILABLE,
        ErroChamada::Motor(_) => StatusCode::BAD_GATEWAY,
    };
    falhar_socket(status, erro.to_string())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn chamadas_tabelas_batem_com_o_inventario() {
        let tabela: BTreeSet<String> = ROTAS_CHAMADAS
            .iter()
            .chain(ROTAS_DE_PESSOA)
            .map(|r| format!("{} {}", format!("{:?}", r.metodo).to_uppercase(), r.caminho))
            .collect();
        assert_eq!(
            ROTAS_CHAMADAS.len() + ROTAS_DE_PESSOA.len(),
            tabela.len(),
            "rota repetida nas tabelas"
        );
        assert_eq!(
            tabela,
            crate::servidor::rotas_do_inventario("Rotas das chamadas"),
            "as tabelas diferem das rotas do inventário"
        );
    }
}
