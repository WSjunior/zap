//! A fila de pedidos do agente: configuração, pendências, posse, conclusão, início do gateway e
//! a marca de saúde.

use std::sync::Arc;

use axum::http::StatusCode;

use zap_api::{ConfiguracaoAgente, CorpoAssumir, CorpoConcluir, CorpoIniciar};
use zap_historico::{META_AGENTE_ERRO, META_AGENTE_NOME, META_AGENTE_VISTO};
use zap_regras::agente::Politica;

use super::{Agente, Saida, falhar, ler, ok, responder};
use crate::servidor::pedido::Pedido;

/// Tamanho máximo, em caracteres, do nome do agente.
const MAXIMO_NOME: usize = 40;

/// O corpo de `POST /agente/estado`.
#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct CorpoEstado {
    erro: String,
}

/// `GET /agente/configuracao` e `GET /conta`: o dono, os autorizados (com o dono) e os grupos
/// do `conta.toml`, ou 503 quando ele não vale.
pub(super) async fn configuracao(agente: Arc<Agente>, _pedido: Pedido) -> Saida {
    let politica = agente.politica().await?;
    Ok(responder(StatusCode::OK, &configuracao_de(&politica)))
}

/// A configuração que o `/agente/configuracao` e o `GET /conta` devolvem.
pub(crate) fn configuracao_de(politica: &Politica) -> ConfiguracaoAgente {
    ConfiguracaoAgente {
        dono: politica.dono().to_owned(),
        autorizados: politica.autorizados().to_vec(),
        grupos: politica.grupos().to_vec(),
    }
}

/// `GET /agente/pendentes?depois=`: os pedidos depois do cursor, com quem pediu e a escolha do
/// dono quando a entrada é a resposta a um menu de aprovação.
pub(super) async fn pendentes(agente: Arc<Agente>, pedido: Pedido) -> Saida {
    let depois = match pedido.consulta("depois") {
        "" => 0,
        texto => texto
            .parse::<i64>()
            .ok()
            .filter(|n| *n >= 0)
            .ok_or_else(|| falhar(StatusCode::BAD_REQUEST, "cursor de pendências inválido"))?,
    };
    let politica = agente.politica().await?;
    let agora = agente.agora();
    let consulta = politica.clone();
    let mut entradas = agente
        .servico
        .banco()
        .ler(move |h| h.pendentes_agente(&consulta, depois, agora))
        .await
        .map_err(|erro| falhar(StatusCode::SERVICE_UNAVAILABLE, erro.to_string()))?;
    for entrada in &mut entradas {
        let m = &entrada.mensagem;
        if !politica.e_dono(&m.conversa) || !politica.e_dono(&m.remetente) || m.de_mim {
            continue;
        }
        let id = m.id.clone();
        entrada.aprovacao = agente
            .servico
            .banco()
            .ler(move |h| h.escolha_aprovacao(&id))
            .await
            .map_err(|_| {
                falhar(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "escolha local indisponível",
                )
            })?;
    }
    Ok(responder(StatusCode::OK, &entradas))
}

/// `POST /agente/assumir {seq, gateway}`: 409 quando o pedido não pode ser assumido.
pub(super) async fn assumir(agente: Arc<Agente>, pedido: Pedido) -> Saida {
    let corpo: CorpoAssumir = ler(pedido).await?;
    let politica = agente.politica().await?;
    agente
        .servico
        .banco()
        .usar(move |h| h.assumir_agente(&politica, corpo.seq, &corpo.gateway))
        .await
        .map_err(|erro| falhar(StatusCode::CONFLICT, erro.to_string()))?;
    Ok(ok())
}

/// `POST /agente/concluir {seq, gateway, estado, erro}`: 409 quando o pedido não é desse
/// gateway ou o estado é inválido.
pub(super) async fn concluir(agente: Arc<Agente>, pedido: Pedido) -> Saida {
    let corpo: CorpoConcluir = ler(pedido).await?;
    agente
        .servico
        .banco()
        .usar(move |h| h.concluir_agente(corpo.seq, &corpo.gateway, &corpo.estado, &corpo.erro))
        .await
        .map_err(|erro| falhar(StatusCode::CONFLICT, erro.to_string()))?;
    Ok(ok())
}

/// `POST /agente/iniciar {gateway, nome}`: marca como incertos os pedidos de outros gateways em
/// execução e guarda o nome do agente, que vai nas estatísticas de envio (sem nome, fica o que
/// já estava).
pub(super) async fn iniciar(agente: Arc<Agente>, pedido: Pedido) -> Saida {
    let corpo: CorpoIniciar = ler(pedido).await?;
    let nome = corpo.nome.trim().to_owned();
    if nome.chars().count() > MAXIMO_NOME {
        return Err(falhar(
            StatusCode::BAD_REQUEST,
            "nome do agente longo demais",
        ));
    }
    agente
        .servico
        .banco()
        .usar(move |h| {
            h.iniciar_agente(&corpo.gateway)?;
            if nome.is_empty() {
                return Ok(());
            }
            h.definir_meta(META_AGENTE_NOME, &nome)
        })
        .await
        .map_err(|erro| falhar(StatusCode::CONFLICT, erro.to_string()))?;
    Ok(ok())
}

/// `POST /agente/estado {erro}`: grava quando o agente foi visto e o último erro dele.
pub(super) async fn estado(agente: Arc<Agente>, pedido: Pedido) -> Saida {
    let corpo: CorpoEstado = ler(pedido).await?;
    let visto = agente.agora().as_second().to_string();
    agente
        .servico
        .banco()
        .usar(move |h| {
            h.definir_meta(META_AGENTE_VISTO, &visto)?;
            h.definir_meta(META_AGENTE_ERRO, &corpo.erro)
        })
        .await
        .map_err(|erro| falhar(StatusCode::SERVICE_UNAVAILABLE, erro.to_string()))?;
    Ok(ok())
}
