//! O envio idempotente das respostas do agente e os menus de aprovação ao dono.

use std::sync::Arc;

use axum::http::StatusCode;
use axum::response::Response;

use zap_api::{CorpoAprovacao, CorpoEnviarAgente, MenuAprovacao, PedidoEnvio, RespostaEnvio};
use zap_historico::{ErroHistorico, RespostaAgente};
use zap_regras::agente::Politica;

use super::{Agente, Escopo, Saida, falhar, ler, responder};
use crate::acoes::ErroAcao;
use crate::envio_unico::{self, MAXIMO_CHAVE};
use crate::erro::ErroServico;
use crate::servidor::erros::status_da_acao;
use crate::servidor::pedido::Pedido;
use crate::tarefa::aguardar;

/// O erro gravado de uma aprovação que falhou: o erro do envio pode trazer o pedido do modelo.
const ERRO_APROVACAO: &str = "Falha no envio de aprovação; confira a conversa antes de repetir.";

/// Recado da reserva que já existe sem envio confirmado.
const JA_TENTADA: &str = "resultado do envio incerto ou falho; confira antes de repetir";

/// Recado da aprovação fora da conversa com o dono.
const APROVACAO_RESTRITA: &str = "aprovação restrita à conversa com o dono da conta";

/// `POST /agente/enviar {chave, para, texto}`: o texto do agente, idempotente pela chave.
pub(super) async fn enviar(agente: Arc<Agente>, pedido: Pedido) -> Saida {
    let escopo = Escopo::do_pedido(&pedido);
    let corpo: CorpoEnviarAgente = ler(pedido).await?;
    let pedido = PedidoEnvio {
        para: corpo.para,
        texto: corpo.texto,
        tipo: "texto".to_owned(),
        origem: "aviso".to_owned(),
        agente: agente.nome().await,
        ..PedidoEnvio::default()
    };
    Ok(enviar_idempotente(&agente, &escopo, &corpo.chave, pedido, None).await)
}

/// `GET /agente/aprovacoes?chave=&opcao=`: a confirmação durável do menu enviado com a chave,
/// sem corpo nem opções (a releitura do agente, que nunca reenvia).
pub(super) async fn confirmar_aprovacao(agente: Arc<Agente>, pedido: Pedido) -> Saida {
    let escopo = Escopo::do_pedido(&pedido);
    let politica = agente.politica().await?;
    if !agente.autoriza_resposta(&escopo, politica.dono()).await {
        return Err(falhar(StatusCode::FORBIDDEN, APROVACAO_RESTRITA));
    }
    let (chave, opcao) = (
        pedido.consulta("chave").to_owned(),
        pedido.consulta("opcao").to_owned(),
    );
    if chave.trim().is_empty()
        || chave.len() > MAXIMO_CHAVE
        || opcao.is_empty()
        || opcao.len() > MAXIMO_CHAVE
    {
        return Err(falhar(
            StatusCode::BAD_REQUEST,
            "identidade de aprovação inválida",
        ));
    }
    let confirmacao = agente
        .servico
        .banco()
        .ler(move |h| h.confirmar_menu_aprovacao(&politica, &chave, &opcao))
        .await;
    match confirmacao {
        Ok(confirmacao) => Ok(responder(StatusCode::OK, &confirmacao)),
        Err(ErroServico::Historico(ErroHistorico::NaoEncontrado)) => {
            Err(falhar(StatusCode::NOT_FOUND, "aprovação não encontrada"))
        }
        Err(_) => Err(falhar(
            StatusCode::SERVICE_UNAVAILABLE,
            "confirmação local indisponível",
        )),
    }
}

/// `POST /agente/aprovacoes {chave, para, texto, titulo, botao, opcoes}`: o menu de aprovação
/// ao dono, idempotente pela chave.
pub(super) async fn enviar_aprovacao(agente: Arc<Agente>, pedido: Pedido) -> Saida {
    let escopo = Escopo::do_pedido(&pedido);
    let corpo: CorpoAprovacao = ler(pedido).await?;
    let politica = agente.politica().await?;
    // O dono está sempre entre os autorizados: o envio idempotente confere o resto.
    if !politica.e_dono(&corpo.para) {
        return Err(falhar(StatusCode::FORBIDDEN, APROVACAO_RESTRITA));
    }
    if !menu_valido(&corpo.menu) || corpo.texto.trim().is_empty() || corpo.texto.len() > 16000 {
        return Err(falhar(
            StatusCode::BAD_REQUEST,
            "menu inválido: use 2 a 4 escolhas opacas",
        ));
    }
    let pedido = PedidoEnvio {
        menu: Some(corpo.menu),
        para: corpo.para,
        texto: corpo.texto,
        tipo: "aprovacao".to_owned(),
        origem: "aviso".to_owned(),
        agente: agente.nome().await,
        ..PedidoEnvio::default()
    };
    let aprovacao = Some(politica);
    Ok(enviar_idempotente(&agente, &escopo, &corpo.chave, pedido, aprovacao).await)
}

/// Envia `pedido` uma vez só pela `chave`: confere o destino, reserva a chave como incerta,
/// envia, e grava o resultado. A mesma chave com o mesmo pedido devolve o id já confirmado, ou
/// 409 quando o resultado não foi confirmado; com outro pedido, 409.
///
/// O envio e a gravação do resultado rodam numa tarefa própria: se quem pediu desistir no meio,
/// o resultado ainda é gravado. O menu de aprovação leva a política com que foi autorizado: o
/// controle dele é registrado com ela, mesmo que o `conta.toml` mude durante o envio.
pub(super) async fn enviar_idempotente(
    agente: &Arc<Agente>,
    escopo: &Escopo,
    chave: &str,
    pedido: PedidoEnvio,
    aprovacao: Option<Politica>,
) -> Response {
    if !agente.autoriza_resposta(escopo, &pedido.para).await {
        return nao_autorizado();
    }
    if chave.trim().is_empty()
        || chave.len() > MAXIMO_CHAVE
        || (pedido.tipo == "texto" && pedido.texto.trim().is_empty())
    {
        return falhar(StatusCode::BAD_REQUEST, "resposta inválida");
    }
    let reserva = envio_unico::reservar(&agente.servico, chave, pedido).await;
    let (pedido, reserva) = match reserva {
        Ok(reserva) => reserva,
        Err(erro) => return falhar(StatusCode::CONFLICT, erro.to_string()),
    };
    if !reserva.nova {
        return if reserva.resposta.estado == "enviada" {
            responder(
                StatusCode::OK,
                &RespostaEnvio {
                    id: reserva.resposta.id,
                    em: agente.servico.horario(reserva.resposta.em),
                },
            )
        } else {
            falhar(StatusCode::CONFLICT, JA_TENTADA)
        };
    }
    let (agente, chave) = (Arc::clone(agente), chave.to_owned());
    let tarefa =
        tokio::spawn(async move { enviar_e_registrar(&agente, &chave, pedido, aprovacao).await });
    aguardar(tarefa).await
}

/// O envio reservado e a gravação do resultado.
async fn enviar_e_registrar(
    agente: &Agente,
    chave: &str,
    pedido: PedidoEnvio,
    aprovacao: Option<Politica>,
) -> Response {
    let ids: Vec<String> = pedido
        .menu
        .as_ref()
        .map(|m| m.opcoes.iter().map(|o| o.id.clone()).collect())
        .unwrap_or_default();
    let para = pedido.para.clone();
    let resultado = agente.acoes.enviar_pedido(pedido).await;
    let registro = match &resultado {
        Ok(resposta) => RespostaAgente {
            estado: "enviada".to_owned(),
            id: resposta.id.clone(),
            em: envio_unico::segundos(&resposta.em).unwrap_or_else(|| agente.agora().as_second()),
            erro: String::new(),
        },
        Err(erro) => RespostaAgente {
            estado: if erro.pode_ter_saido() {
                "incerto"
            } else {
                "falha"
            }
            .to_owned(),
            erro: if aprovacao.is_some() {
                ERRO_APROVACAO.to_owned()
            } else {
                erro.to_string()
            },
            ..RespostaAgente::default()
        },
    };
    if let (Some(politica), Ok(resposta)) = (aprovacao, &resultado) {
        let (id, agora) = (resposta.id.clone(), agente.agora());
        let controle = agente
            .servico
            .banco()
            .usar(move |h| h.registrar_menu_aprovacao(&politica, &id, &para, &ids, agora))
            .await;
        if controle.is_err() {
            return falhar(
                StatusCode::SERVICE_UNAVAILABLE,
                "envio tentado; controle local indisponível",
            );
        }
    }
    let chave = chave.to_owned();
    let gravado = agente
        .servico
        .banco()
        .usar(move |h| h.registrar_resposta_agente(&chave, &registro))
        .await;
    if gravado.is_err() {
        return falhar(
            StatusCode::SERVICE_UNAVAILABLE,
            "envio tentado; confirmação local indisponível",
        );
    }
    match resultado {
        Ok(resposta) => responder(StatusCode::OK, &resposta),
        Err(erro) => falha_do_envio(&erro),
    }
}

/// A falha do envio, que vai para o log, com o status do `/enviar`: 502 só quando a mensagem pode ter
/// saído; o 4xx e o 503 dizem que não saiu.
fn falha_do_envio(erro: &ErroAcao) -> Response {
    log::warn!("envio do agente falhou: {erro}");
    let status = match status_da_acao(erro) {
        _ if erro.pode_ter_saido() => StatusCode::BAD_GATEWAY,
        StatusCode::BAD_GATEWAY => StatusCode::SERVICE_UNAVAILABLE,
        status => status,
    };
    falhar(status, erro.to_string())
}

/// O 403 do destino que o agente não pode responder.
pub(super) fn nao_autorizado() -> Response {
    falhar(
        StatusCode::FORBIDDEN,
        "destino não autorizado para o agente",
    )
}

/// O menu tem título, botão e de 2 a 4 opções opacas, distintas e com título (os tamanhos em
/// bytes).
fn menu_valido(menu: &MenuAprovacao) -> bool {
    if menu.titulo.trim().is_empty()
        || menu.titulo.len() > 240
        || menu.botao.trim().is_empty()
        || menu.botao.len() > 80
        || !(2..=4).contains(&menu.opcoes.len())
    {
        return false;
    }
    let mut vistos: Vec<&str> = Vec::with_capacity(menu.opcoes.len());
    for opcao in &menu.opcoes {
        if opcao.id.is_empty()
            || opcao.id.len() > MAXIMO_CHAVE
            || opcao.id.contains(['\r', '\n', '\0'])
            || vistos.contains(&opcao.id.as_str())
            || opcao.titulo.trim().is_empty()
            || opcao.titulo.len() > 240
            || opcao.descricao.len() > 480
        {
            return false;
        }
        vistos.push(&opcao.id);
    }
    true
}

#[cfg(test)]
mod tests {
    use zap_api::OpcaoAprovacao;

    use super::*;

    #[test]
    fn menu_valido_recusa_opcoes_repetidas_vazias_ou_com_quebra() {
        let opcao = |id: &str| OpcaoAprovacao {
            id: id.to_owned(),
            titulo: "Uma vez".to_owned(),
            descricao: String::new(),
        };
        let menu = |opcoes: Vec<OpcaoAprovacao>| MenuAprovacao {
            titulo: "Permissão".to_owned(),
            botao: "Escolher".to_owned(),
            opcoes,
        };
        assert!(menu_valido(&menu(vec![opcao("a"), opcao("b")])));
        assert!(
            !menu_valido(&menu(vec![opcao("a"), opcao("a")])),
            "repetida"
        );
        assert!(!menu_valido(&menu(vec![opcao("a")])), "uma só");
        assert!(
            !menu_valido(&menu(vec![opcao("a"), opcao("b\n")])),
            "quebra"
        );
        assert!(!menu_valido(&menu(vec![opcao("a"), opcao("")])), "vazia");
        assert!(
            !menu_valido(&menu(vec![
                opcao("a"),
                opcao("b"),
                opcao("c"),
                opcao("d"),
                opcao("e")
            ])),
            "cinco"
        );
    }
}
