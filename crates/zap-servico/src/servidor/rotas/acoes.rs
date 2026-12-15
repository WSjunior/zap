//! Ações da página sobre conversas e mensagens: envio de texto, contatos e enquete, lida,
//! arquivar, fixar, silenciar, reagir, editar, apagar, encaminhar, favoritar, temporárias e a
//! decisão dos menus interativos.

use std::sync::Arc;

use axum::http::StatusCode;
use serde::Deserialize;

use zap_api::{
    CorpoApagar, CorpoContatos, CorpoEditar, CorpoEncaminhar, CorpoEnquete, CorpoEnviarTexto,
    CorpoInteracao, CorpoReagir, CorpoSilenciar, CorpoSim, CorpoTemporarias, CorpoVotar,
    ListaMensagens, Marcadas, RespostaInteracao,
};

use super::Saida;
use crate::acoes::MAXIMO_OPCAO;
use crate::servidor::Api;
use crate::servidor::erros::{self, ok_ou_falha, valor_ou_falha};
use crate::servidor::pedido::{LIMITE_JSON, Pedido, ler_json};

/// Corpo máximo da decisão de um menu interativo.
const LIMITE_DECISAO: usize = 1024;

/// `POST /api/conversas/{jid}/mensagens`: envia um texto, citando e mencionando.
pub(super) async fn enviar(api: Arc<Api>, pedido: Pedido) -> Saida {
    let jid = pedido.parametro("jid").to_owned();
    let corpo: CorpoEnviarTexto = pedido.json().await?;
    Ok(valor_ou_falha(
        api.acoes
            .enviar_texto(&jid, &corpo.texto, &corpo.cita_id, &corpo.mencoes)
            .await,
    ))
}

/// `POST /api/conversas/{jid}/lida`.
pub(super) async fn lida(api: Arc<Api>, pedido: Pedido) -> Saida {
    Ok(ok_ou_falha(
        api.acoes.marcar_lida(pedido.parametro("jid")).await,
    ))
}

/// `POST /api/conversas/{jid}/nao-lida`.
pub(super) async fn nao_lida(api: Arc<Api>, pedido: Pedido) -> Saida {
    Ok(ok_ou_falha(
        api.acoes.marcar_nao_lida(pedido.parametro("jid")).await,
    ))
}

/// `POST /api/conversas/{jid}/abrir`: a conversa aberta na página (presença do contato).
pub(super) async fn abrir(api: Arc<Api>, pedido: Pedido) -> Saida {
    Ok(ok_ou_falha(
        api.acoes.abrir_conversa(pedido.parametro("jid")).await,
    ))
}

/// `POST /api/conversas/{jid}/arquivar` com `{"sim"}`.
pub(super) async fn arquivar(api: Arc<Api>, pedido: Pedido) -> Saida {
    let jid = pedido.parametro("jid").to_owned();
    let corpo: CorpoSim = pedido.json().await?;
    Ok(ok_ou_falha(api.acoes.arquivar(&jid, corpo.sim).await))
}

/// `POST /api/conversas/{jid}/fixar` com `{"sim"}`.
pub(super) async fn fixar(api: Arc<Api>, pedido: Pedido) -> Saida {
    let jid = pedido.parametro("jid").to_owned();
    let corpo: CorpoSim = pedido.json().await?;
    Ok(ok_ou_falha(api.acoes.fixar(&jid, corpo.sim).await))
}

/// `POST /api/conversas/{jid}/digitando` com `{"sim"}`.
pub(super) async fn digitando(api: Arc<Api>, pedido: Pedido) -> Saida {
    let jid = pedido.parametro("jid").to_owned();
    let corpo: CorpoSim = pedido.json().await?;
    Ok(ok_ou_falha(api.acoes.digitando(&jid, corpo.sim).await))
}

/// `POST /api/conversas/{jid}/silenciar` com `{"ate"}` (`-1` para sempre, `0` para tirar).
pub(super) async fn silenciar(api: Arc<Api>, pedido: Pedido) -> Saida {
    let jid = pedido.parametro("jid").to_owned();
    let corpo: CorpoSilenciar = pedido.json().await?;
    Ok(ok_ou_falha(api.acoes.silenciar(&jid, corpo.ate).await))
}

/// `GET /api/conversas/{jid}/mensagens/{id}/interacao`: o menu interativo da mensagem, ou
/// `null` sem menu.
pub(super) async fn interacao(api: Arc<Api>, pedido: Pedido) -> Saida {
    let menu = api
        .acoes
        .interacao(pedido.parametro("jid"), pedido.parametro("id"))
        .await;
    Ok(erros::json(StatusCode::OK, &menu))
}

/// `POST /api/conversas/{jid}/mensagens/{id}/interacao` com `{"opcao"}`: a escolha volta ao
/// bot uma vez só. Qualquer falha é 409: a decisão pode já ter saído e não deve ser repetida.
pub(super) async fn decidir(api: Arc<Api>, pedido: Pedido) -> Saida {
    let jid = pedido.parametro("jid").to_owned();
    let id = pedido.parametro("id").to_owned();
    let opcao = pedido
        .bytes(LIMITE_DECISAO)
        .await
        .ok()
        .and_then(|corpo| ler_decisao(&corpo))
        .ok_or_else(|| erros::falhar(StatusCode::BAD_REQUEST, "decisão inválida"))?;
    match api.acoes.responder_interacao(&jid, &id, &opcao).await {
        Ok(()) => Ok(erros::json(
            StatusCode::OK,
            &RespostaInteracao {
                estado: "aguardando".to_owned(),
                mensagem: "Decisão enviada; aguardando o motor de aprovação.".to_owned(),
            },
        )),
        Err(_) => Err(erros::falhar(
            StatusCode::CONFLICT,
            "Decisão encerrada ou envio não confirmado. Não reenvie automaticamente.",
        )),
    }
}

/// `POST /api/conversas/{jid}/mensagens/{id}/reagir` com `{"emoji"}` (vazio tira a reação).
pub(super) async fn reagir(api: Arc<Api>, pedido: Pedido) -> Saida {
    let (jid, id) = jid_e_id(&pedido);
    let corpo: CorpoReagir = pedido.json().await?;
    Ok(ok_ou_falha(api.acoes.reagir(&jid, &id, &corpo.emoji).await))
}

/// `POST /api/conversas/{jid}/mensagens/{id}/editar` com `{"texto"}`.
pub(super) async fn editar(api: Arc<Api>, pedido: Pedido) -> Saida {
    let (jid, id) = jid_e_id(&pedido);
    let corpo: CorpoEditar = pedido.json().await?;
    Ok(ok_ou_falha(api.acoes.editar(&jid, &id, &corpo.texto).await))
}

/// `POST /api/conversas/{jid}/mensagens/{id}/apagar`: revoga para todos; com
/// `{"paraMim": true}`, apaga só para a conta. Sem corpo (o formato antigo), revoga.
pub(super) async fn apagar(api: Arc<Api>, pedido: Pedido) -> Saida {
    let (jid, id) = jid_e_id(&pedido);
    let corpo = pedido.bytes(LIMITE_JSON).await.map_err(|erro| {
        erros::falhar(StatusCode::BAD_REQUEST, format!("pedido inválido: {erro}"))
    })?;
    let corpo = match ler_json::<CorpoApagar>(&corpo) {
        Ok(corpo) => corpo,
        Err(motivo) if motivo == "EOF" => CorpoApagar::default(),
        Err(motivo) => {
            return Err(erros::falhar(
                StatusCode::BAD_REQUEST,
                format!("pedido inválido: {motivo}"),
            ));
        }
    };
    let resultado = if corpo.para_mim {
        api.acoes.apagar_para_mim(&jid, &id).await
    } else {
        api.acoes.apagar(&jid, &id).await
    };
    Ok(ok_ou_falha(resultado))
}

/// `POST /api/conversas/{jid}/mensagens/{id}/encaminhar` com `{"destinos"}`.
pub(super) async fn encaminhar(api: Arc<Api>, pedido: Pedido) -> Saida {
    let (jid, id) = jid_e_id(&pedido);
    let corpo: CorpoEncaminhar = pedido.json().await?;
    Ok(ok_ou_falha(
        api.acoes.encaminhar(&jid, &id, &corpo.destinos).await,
    ))
}

/// `POST /api/conversas/{jid}/contatos` com `{"contatos"}`: um cartão por contato.
pub(super) async fn enviar_contatos(api: Arc<Api>, pedido: Pedido) -> Saida {
    let jid = pedido.parametro("jid").to_owned();
    let corpo: CorpoContatos = pedido.json().await?;
    Ok(valor_ou_falha(
        api.acoes
            .enviar_contatos(&jid, &corpo.contatos)
            .await
            .map(|mensagens| ListaMensagens { mensagens }),
    ))
}

/// `POST /api/marcar-todas`: marca todas as conversas como lidas e diz quantas eram.
pub(super) async fn marcar_todas(api: Arc<Api>, _pedido: Pedido) -> Saida {
    Ok(valor_ou_falha(api.acoes.marcar_todas_lidas().await.map(
        |n| Marcadas {
            n: i64::try_from(n).unwrap_or(i64::MAX),
        },
    )))
}

/// `POST /api/conversas/{jid}/mensagens/{id}/favoritar` com `{"sim"}`.
pub(super) async fn favoritar_mensagem(api: Arc<Api>, pedido: Pedido) -> Saida {
    let (jid, id) = jid_e_id(&pedido);
    let corpo: CorpoSim = pedido.json().await?;
    Ok(ok_ou_falha(
        api.acoes.favoritar_mensagem(&jid, &id, corpo.sim).await,
    ))
}

/// `POST /api/conversas/{jid}/favorita` com `{"sim"}`: a conversa entre as favoritas.
pub(super) async fn favorita(api: Arc<Api>, pedido: Pedido) -> Saida {
    let jid = pedido.parametro("jid").to_owned();
    let corpo: CorpoSim = pedido.json().await?;
    Ok(ok_ou_falha(
        api.acoes.favoritar_conversa(&jid, corpo.sim).await,
    ))
}

/// `POST /api/conversas/{jid}/limpar`: apaga as mensagens e mantém a conversa.
pub(super) async fn limpar(api: Arc<Api>, pedido: Pedido) -> Saida {
    Ok(ok_ou_falha(
        api.acoes.limpar_conversa(pedido.parametro("jid")).await,
    ))
}

/// `POST /api/conversas/{jid}/anteriores`: pede ao celular as mensagens antigas.
pub(super) async fn anteriores(api: Arc<Api>, pedido: Pedido) -> Saida {
    Ok(ok_ou_falha(
        api.acoes.carregar_anteriores(pedido.parametro("jid")).await,
    ))
}

/// `POST /api/conversas/{jid}/apagar`: apaga a conversa.
pub(super) async fn apagar_conversa(api: Arc<Api>, pedido: Pedido) -> Saida {
    Ok(ok_ou_falha(
        api.acoes.apagar_conversa(pedido.parametro("jid")).await,
    ))
}

/// `POST /api/conversas/{jid}/temporarias` com `{"segundos"}` (`0` desliga).
pub(super) async fn temporarias(api: Arc<Api>, pedido: Pedido) -> Saida {
    let jid = pedido.parametro("jid").to_owned();
    let corpo: CorpoTemporarias = pedido.json().await?;
    Ok(ok_ou_falha(
        api.acoes.definir_temporarias(&jid, corpo.segundos).await,
    ))
}

/// `POST /api/conversas/{jid}/enquete` com `{"pergunta", "opcoes", "multipla"}`.
pub(super) async fn enquete(api: Arc<Api>, pedido: Pedido) -> Saida {
    let jid = pedido.parametro("jid").to_owned();
    let corpo: CorpoEnquete = pedido.json().await?;
    Ok(valor_ou_falha(
        api.acoes
            .enviar_enquete(&jid, &corpo.pergunta, &corpo.opcoes, corpo.multipla)
            .await,
    ))
}

/// `POST /api/conversas/{jid}/mensagens/{id}/votar` com `{"opcoes"}`.
pub(super) async fn votar(api: Arc<Api>, pedido: Pedido) -> Saida {
    let (jid, id) = jid_e_id(&pedido);
    let corpo: CorpoVotar = pedido.json().await?;
    Ok(ok_ou_falha(api.acoes.votar(&jid, &id, &corpo.opcoes).await))
}

/// O `{jid}` e o `{id}` do caminho.
fn jid_e_id(pedido: &Pedido) -> (String, String) {
    (
        pedido.parametro("jid").to_owned(),
        pedido.parametro("id").to_owned(),
    )
}

/// A opção da decisão: um único objeto JSON só com `opcao`, de 1 a 256 bytes. Campo a mais ou um
/// segundo valor JSON depois do objeto recusam o pedido.
fn ler_decisao(corpo: &[u8]) -> Option<String> {
    let mut valores = serde_json::Deserializer::from_slice(corpo).into_iter::<serde_json::Value>();
    let valor = valores.next()?.ok()?;
    if valores.next().is_some() {
        return None;
    }
    let decisao = CorpoInteracao::deserialize(valor).ok()?;
    (!decisao.opcao.is_empty() && decisao.opcao.len() <= MAXIMO_OPCAO).then_some(decisao.opcao)
}
