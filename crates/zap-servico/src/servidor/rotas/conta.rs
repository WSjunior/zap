//! A conta: estado da conexão, contato, bloqueados, modo anônimo, número, perfil, privacidade,
//! agenda e armazenamento.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use axum::http::StatusCode;
use axum::response::Response;

use zap_api::{
    Agendamento, Armazenamento, Bloqueados, CorpoBloquear, CorpoPerfil, CorpoPrivacidade,
    EstadoConexao, ListaAgendamentos, ModoAnonimo, SoJid,
};

use super::Saida;
use crate::agenda::Agendador;
use crate::servidor::Api;
use crate::servidor::erros::{self, ok_ou_falha, valor_ou_falha};
use crate::servidor::pedido::Pedido;

/// `GET /api/estado`: conexão, conta e modo anônimo.
pub(super) async fn estado(api: Arc<Api>, _pedido: Pedido) -> Saida {
    let motor = api.servico.motor();
    Ok(erros::json(
        StatusCode::OK,
        &EstadoConexao {
            conectado: motor.conectado(),
            eu: motor.eu().map(|jid| jid.to_string()).unwrap_or_default(),
            anonimo: api.acoes.modo_anonimo(),
            recebendo: api.recebendo.load(Ordering::Relaxed),
            pareamento: None,
        },
    ))
}

/// `POST /api/desconectar`: logout no WhatsApp; a conta volta a esperar a conexão.
pub(super) async fn desconectar(api: Arc<Api>, _pedido: Pedido) -> Saida {
    Ok(ok_ou_falha(api.acoes.desconectar().await))
}

/// `GET /api/conversas/{jid}/contato`: recado e foto do contato.
pub(super) async fn contato(api: Arc<Api>, pedido: Pedido) -> Saida {
    Ok(valor_ou_falha(
        api.acoes.contato(pedido.parametro("jid")).await,
    ))
}

/// `GET /api/bloqueados`.
pub(super) async fn bloqueados(api: Arc<Api>, _pedido: Pedido) -> Saida {
    Ok(valor_ou_falha(
        api.acoes.bloqueados().await.map(|jids| Bloqueados { jids }),
    ))
}

/// `POST /api/bloqueados` com `{"jid", "bloquear"}`.
pub(super) async fn bloquear(api: Arc<Api>, pedido: Pedido) -> Saida {
    let corpo: CorpoBloquear = pedido.json().await?;
    Ok(ok_ou_falha(
        api.acoes.bloquear(&corpo.jid, corpo.bloquear).await,
    ))
}

/// `POST /api/anonimo` com `{"ligado"}`.
pub(super) async fn anonimo(api: Arc<Api>, pedido: Pedido) -> Saida {
    let corpo: ModoAnonimo = pedido.json().await?;
    Ok(ok_ou_falha(
        api.acoes.definir_modo_anonimo(corpo.ligado).await,
    ))
}

/// `GET /api/numero?n=`: o JID do número no WhatsApp, vazio quando não está.
pub(super) async fn numero(api: Arc<Api>, pedido: Pedido) -> Saida {
    Ok(valor_ou_falha(
        api.acoes
            .numero_no_whatsapp(pedido.consulta("n"))
            .await
            .map(|jid| SoJid { jid }),
    ))
}

/// `GET /api/perfil`: nome de exibição, recado e foto da conta.
pub(super) async fn perfil(api: Arc<Api>, _pedido: Pedido) -> Saida {
    Ok(valor_ou_falha(api.acoes.perfil().await))
}

/// `POST /api/perfil` com `{"nome", "recado"}`: o campo ausente fica como está.
pub(super) async fn definir_perfil(api: Arc<Api>, pedido: Pedido) -> Saida {
    let corpo: CorpoPerfil = pedido.json().await?;
    Ok(ok_ou_falha(
        api.acoes.definir_perfil(corpo.nome, corpo.recado).await,
    ))
}

/// `GET /api/privacidade`.
pub(super) async fn privacidade(api: Arc<Api>, _pedido: Pedido) -> Saida {
    Ok(valor_ou_falha(api.acoes.privacidade().await))
}

/// `POST /api/privacidade` com `{"nome", "valor"}`.
pub(super) async fn definir_privacidade(api: Arc<Api>, pedido: Pedido) -> Saida {
    let corpo: CorpoPrivacidade = pedido.json().await?;
    Ok(ok_ou_falha(
        api.acoes
            .definir_privacidade(&corpo.nome, &corpo.valor)
            .await,
    ))
}

/// `GET /api/agendamentos`: lista vazia sem a agenda.
pub(super) async fn agendamentos(api: Arc<Api>, _pedido: Pedido) -> Saida {
    let agendamentos = match &api.agenda {
        Some(agenda) => agenda
            .listar()
            .await
            .map_err(|erro| erros::falhar(StatusCode::INTERNAL_SERVER_ERROR, erro.to_string()))?,
        None => Vec::new(),
    };
    Ok(erros::json(
        StatusCode::OK,
        &ListaAgendamentos { agendamentos },
    ))
}

/// `POST /api/agendamentos`: cria ou altera; a recusa vem em 400 com o motivo.
pub(super) async fn salvar_agendamento(api: Arc<Api>, pedido: Pedido) -> Saida {
    let agenda = agenda(&api)?;
    let agendamento: Agendamento = pedido.json().await?;
    match agenda.salvar(agendamento).await {
        Ok(salvo) => Ok(erros::json(StatusCode::OK, &salvo)),
        Err(erro) => Err(erros::falhar(StatusCode::BAD_REQUEST, erro.to_string())),
    }
}

/// `POST /api/agendamentos/{id}/apagar`.
pub(super) async fn apagar_agendamento(api: Arc<Api>, pedido: Pedido) -> Saida {
    let agenda = agenda(&api)?;
    let id = id_do_agendamento(&pedido)?;
    Ok(ok_ou_falha(agenda.apagar(id).await))
}

/// `POST /api/agendamentos/{id}/enviar`: envia agora, fora do horário.
pub(super) async fn enviar_agendamento(api: Arc<Api>, pedido: Pedido) -> Saida {
    let agenda = agenda(&api)?;
    let id = id_do_agendamento(&pedido)?;
    Ok(ok_ou_falha(agenda.enviar_agora(id).await))
}

/// `GET /api/armazenamento`: o espaço da mídia, das fotos, do histórico e da sessão da conta.
pub(super) async fn armazenamento(api: Arc<Api>, _pedido: Pedido) -> Saida {
    let pasta = api.pasta.clone();
    let tamanhos = tokio::task::spawn_blocking(move || Armazenamento {
        midia: tamanho_de(&pasta.join("midia")),
        fotos: tamanho_de(&pasta.join("fotos")),
        banco: tamanho_de(&pasta.join("historico.db"))
            + tamanho_de(&pasta.join("historico.db-wal")),
        sessao: tamanho_de(&pasta.join("sessao.db")),
    })
    .await
    .map_err(|erro| erros::falhar(StatusCode::INTERNAL_SERVER_ERROR, erro.to_string()))?;
    Ok(erros::json(StatusCode::OK, &tamanhos))
}

/// `POST /api/armazenamento/limpar-midia`: apaga o cache de mídia; os temporários dos downloads
/// em andamento ficam.
pub(super) async fn limpar_midia(api: Arc<Api>, _pedido: Pedido) -> Saida {
    api.midias.limpar_cache().await;
    Ok(erros::ok())
}

/// A agenda, ou 503 sem ela (as rotas que mudam a agenda).
fn agenda(api: &Api) -> Result<&Agendador, Response> {
    api.agenda
        .as_ref()
        .ok_or_else(|| erros::falhar(StatusCode::SERVICE_UNAVAILABLE, "agenda indisponível"))
}

/// O `{id}` numérico do agendamento.
fn id_do_agendamento(pedido: &Pedido) -> Result<i64, Response> {
    pedido
        .parametro("id")
        .parse()
        .map_err(|_| erros::falhar(StatusCode::BAD_REQUEST, "id inválido"))
}

/// A soma dos arquivos da pasta, ou o tamanho do arquivo; o que não se lê conta zero.
fn tamanho_de(caminho: &Path) -> i64 {
    let Ok(info) = std::fs::symlink_metadata(caminho) else {
        return 0;
    };
    if !info.is_dir() {
        return i64::try_from(info.len()).unwrap_or(i64::MAX);
    }
    let Ok(entradas) = std::fs::read_dir(caminho) else {
        return 0;
    };
    let mut total: i64 = 0;
    for entrada in entradas.filter_map(Result::ok) {
        total = total.saturating_add(tamanho_de(&entrada.path()));
    }
    total
}
