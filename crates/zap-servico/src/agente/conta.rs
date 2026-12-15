//! `POST /conta`: quem pode pedir ao agente da conta, gravado no `conta.toml` (o `GET /conta`
//! é o mesmo do `/agente/configuracao`).
//! O tipo da conta não muda por aqui (o corpo com `tipo` é recusado): marcar e desmarcar é do
//! `zap contas agente`, que reinicia o serviço.

use std::sync::Arc;

use axum::http::StatusCode;

use zap_api::ConfiguracaoAgente;
use zap_regras::agente::Politica;

use super::fila::configuracao_de;
use super::{Agente, Saida, falhar, ler, responder};
use crate::servidor::pedido::Pedido;

/// `POST /conta {dono, autorizados, grupos}`: normaliza, grava o `conta.toml` (troca atômica)
/// e devolve o que ficou gravado; a próxima decisão de autorização já usa a lista nova.
pub(super) async fn gravar(agente: Arc<Agente>, pedido: Pedido) -> Saida {
    let corpo: ConfiguracaoAgente = ler(pedido).await?;
    let politica = Politica::nova(&corpo.dono, &corpo.autorizados, &corpo.grupos)
        .map_err(|erro| falhar(StatusCode::BAD_REQUEST, erro.to_string()))?;
    let (raiz, conta, gravada) = (agente.raiz.clone(), agente.conta.clone(), politica.clone());
    tokio::task::spawn_blocking(move || zap_sock::gravar_conta(&raiz, &conta, &gravada))
        .await
        .map_err(|erro| erro.to_string())
        .and_then(|gravado| gravado.map_err(|erro| erro.to_string()))
        .map_err(|erro| falhar(StatusCode::SERVICE_UNAVAILABLE, erro))?;
    Ok(responder(StatusCode::OK, &configuracao_de(&politica)))
}
