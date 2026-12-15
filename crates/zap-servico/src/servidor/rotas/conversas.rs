//! Consultas da página sobre as conversas: lista, resumo, mensagens, busca, comunidade, mídias da
//! conversa, favoritas, recibos, status, canais, contatos, foco e eventos.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use axum::response::Response;

use zap_api::{
    Foco, GruposComunidade, ListaBusca, ListaCanais, ListaContatos, ListaConversas, ListaMensagens,
    ListaRecibos, ListaStatus, PaginaMensagens,
};
use zap_regras::contas;
use zap_sock::{Cliente, ErroArquivoConta, ErroSock};

use super::{Saida, ler};
use crate::servidor::pedido::Pedido;
use crate::servidor::{Api, erros, sse};

/// Mensagens por página sem `?limite=`.
const LIMITE_PADRAO: usize = 50;

/// O maior `?limite=` aceito, e o limite das favoritas.
const LIMITE_MAXIMO: usize = 200;

/// Validade de um status, em segundos: some depois de 24 horas.
const VALIDADE_STATUS: i64 = 24 * 3600;

/// Prazo da busca de contatos no socket de uma conta de agente.
const PRAZO_CONTATOS: Duration = Duration::from_secs(3);

/// `GET /api/conversas`: as conversas (ou as arquivadas, com `?arquivadas=1`) e quantas estão
/// arquivadas.
pub(super) async fn conversas(api: Arc<Api>, pedido: Pedido) -> Saida {
    let arquivadas = pedido.consulta("arquivadas") == "1";
    let conversas = ler(&api, move |h| h.listar_conversas(arquivadas)).await?;
    let arquivadas = ler(&api, |h| h.contar_arquivadas()).await?;
    Ok(erros::json(
        StatusCode::OK,
        &ListaConversas {
            conversas,
            arquivadas,
        },
    ))
}

/// `GET /api/conversas/{jid}`: o resumo de uma conversa.
pub(super) async fn resumo(api: Arc<Api>, pedido: Pedido) -> Saida {
    let jid = pedido.parametro("jid").to_owned();
    match api.servico.banco().ler(move |h| h.resumo_de(&jid)).await {
        Ok(resumo) => Ok(erros::json(StatusCode::OK, &resumo)),
        Err(_) => Err(erros::falhar(
            StatusCode::NOT_FOUND,
            "conversa não encontrada",
        )),
    }
}

/// `GET /api/conversas/{jid}/mensagens?antes=&limite=`: uma página de mensagens.
pub(super) async fn mensagens(api: Arc<Api>, pedido: Pedido) -> Saida {
    let antes = match pedido.consulta("antes") {
        "" => 0,
        valor => valor
            .parse::<i64>()
            .map_err(|_| erros::falhar(StatusCode::BAD_REQUEST, "antes inválido"))?,
    };
    let limite = match pedido.consulta("limite").parse::<i64>() {
        Ok(n) if n > 0 => usize::try_from(n).map_or(LIMITE_MAXIMO, |n| n.min(LIMITE_MAXIMO)),
        _ => LIMITE_PADRAO,
    };
    let jid = pedido.parametro("jid").to_owned();
    let mensagens = ler(&api, move |h| h.listar_mensagens(&jid, antes, limite)).await?;
    Ok(erros::json(StatusCode::OK, &ListaMensagens { mensagens }))
}

/// `GET /api/busca?q=&conversa=`: busca em todas as conversas ou numa só.
pub(super) async fn buscar(api: Arc<Api>, pedido: Pedido) -> Saida {
    let q = pedido.consulta("q").to_owned();
    let conversa = pedido.consulta("conversa").to_owned();
    let mensagens = if conversa.is_empty() {
        ler(&api, move |h| h.buscar(&q, 50)).await?
    } else {
        ler(&api, move |h| h.buscar_na_conversa(&conversa, &q, 100)).await?
    };
    Ok(erros::json(StatusCode::OK, &ListaBusca { mensagens }))
}

/// `GET /api/comunidades/{jid}`: os grupos da comunidade.
pub(super) async fn comunidade(api: Arc<Api>, pedido: Pedido) -> Saida {
    let jid = pedido.parametro("jid").to_owned();
    let grupos = ler(&api, move |h| h.grupos_da_comunidade(&jid)).await?;
    Ok(erros::json(StatusCode::OK, &GruposComunidade { grupos }))
}

/// `GET /api/conversas/{jid}/midias?categoria=`: a galeria da conversa e o total de mídias.
pub(super) async fn midias(api: Arc<Api>, pedido: Pedido) -> Saida {
    let jid = pedido.parametro("jid").to_owned();
    let categoria = pedido.consulta("categoria").to_owned();
    let conversa = jid.clone();
    let mensagens = ler(&api, move |h| {
        h.listar_midias(&conversa, &categoria, LIMITE_MAXIMO)
    })
    .await?;
    // A falha da contagem vira zero: a galeria já veio.
    let total = ler(&api, move |h| h.contar_midias(&jid)).await.unwrap_or(0);
    Ok(erros::json(
        StatusCode::OK,
        &PaginaMensagens { mensagens, total },
    ))
}

/// `GET /api/favoritas`: as mensagens com estrela de todas as conversas.
pub(super) async fn favoritas(api: Arc<Api>, _pedido: Pedido) -> Saida {
    let mensagens = ler(&api, |h| h.listar_favoritas(LIMITE_MAXIMO)).await?;
    let total = ler(&api, |h| h.contar_favoritas()).await?;
    Ok(erros::json(
        StatusCode::OK,
        &PaginaMensagens { mensagens, total },
    ))
}

/// `GET /api/conversas/{jid}/mensagens/{id}/recibos`: quem recebeu, leu ou ouviu a mensagem.
pub(super) async fn recibos(api: Arc<Api>, pedido: Pedido) -> Saida {
    let jid = pedido.parametro("jid").to_owned();
    let id = pedido.parametro("id").to_owned();
    let recibos = ler(&api, move |h| h.listar_recibos(&jid, &id)).await?;
    Ok(erros::json(StatusCode::OK, &ListaRecibos { recibos }))
}

/// `GET /api/status`: os status das últimas 24 horas, por autor.
pub(super) async fn status(api: Arc<Api>, _pedido: Pedido) -> Saida {
    let desde = api.servico.relogio().agora().as_second() - VALIDADE_STATUS;
    let contatos = ler(&api, move |h| h.listar_status(desde)).await?;
    Ok(erros::json(StatusCode::OK, &ListaStatus { contatos }))
}

/// `GET /api/canais`: os canais seguidos.
pub(super) async fn canais(api: Arc<Api>, _pedido: Pedido) -> Saida {
    let conversas = ler(&api, |h| h.listar_canais()).await?;
    Ok(erros::json(StatusCode::OK, &ListaCanais { conversas }))
}

/// `POST /api/foco`: a conversa aberta e o foco da janela, que decidem a presença.
pub(super) async fn foco(api: Arc<Api>, pedido: Pedido) -> Saida {
    let foco: Foco = pedido.json().await?;
    api.foco.definir(&foco.conversa, foco.focada);
    Ok(erros::ok())
}

/// `GET /api/contatos?q=&conta=`: os contatos desta conta ou, com `conta=<nome>`, os de uma conta
/// de agente pelo socket dela (o destino do agendamento que sai por ela). A conta que não é de
/// agente é recusada, sem cair na conta servida.
pub(super) async fn contatos(api: Arc<Api>, pedido: Pedido) -> Saida {
    let q = pedido.consulta("q").to_owned();
    let conta = pedido.consulta("conta").to_owned();
    if contas::e_principal(&conta) {
        let contatos = ler(&api, move |h| h.buscar_contatos(&q, 50)).await?;
        return Ok(erros::json(StatusCode::OK, &ListaContatos { contatos }));
    }
    let socket = socket_de_agente(&api, &conta).await?;
    let contatos = no_socket(socket, PRAZO_CONTATOS, move |cliente| cliente.contatos(&q))
        .await
        .map_err(|erro| {
            let motivo = match erro {
                ErroSock::Servidor { status, erro } => {
                    format!("serviço da conta {conta}: {erro} (HTTP {status})")
                }
                ErroSock::Json(erro) => erro.to_string(),
                outro => format!("serviço da conta {conta} indisponível: {outro}"),
            };
            erros::falhar(StatusCode::SERVICE_UNAVAILABLE, motivo)
        })?;
    Ok(erros::json(StatusCode::OK, &ListaContatos { contatos }))
}

/// O socket da conta de agente `conta`, conferida no `conta.toml` a cada pedido: marcar uma conta
/// não pede reiniciar a principal.
async fn socket_de_agente(api: &Api, conta: &str) -> Result<PathBuf, Response> {
    let (raiz, nome) = (api.raiz.clone(), conta.to_owned());
    let lida = tokio::task::spawn_blocking(move || zap_sock::ler_conta(&raiz, &nome))
        .await
        .map_err(|erro| erros::falhar(StatusCode::INTERNAL_SERVER_ERROR, erro.to_string()))?;
    match lida {
        Ok(Some(_)) => contas::pasta(&api.raiz, conta)
            .map(|pasta| pasta.join(contas::ARQUIVO_SOCKET))
            .map_err(|erro| erros::falhar(StatusCode::BAD_REQUEST, erro.to_string())),
        Ok(None) => Err(erros::falhar(
            StatusCode::BAD_REQUEST,
            format!("a conta {conta} não é de agente"),
        )),
        Err(ErroArquivoConta::Nome(_)) => {
            Err(erros::falhar(StatusCode::BAD_REQUEST, "conta desconhecida"))
        }
        Err(erro) => Err(erros::falhar(
            StatusCode::SERVICE_UNAVAILABLE,
            erro.to_string(),
        )),
    }
}

/// Uma chamada ao socket de outra conta, fora do runtime (o cliente é síncrono).
async fn no_socket<T, F>(socket: PathBuf, prazo: Duration, chamada: F) -> Result<T, ErroSock>
where
    T: Send + 'static,
    F: FnOnce(&Cliente) -> Result<T, ErroSock> + Send + 'static,
{
    tokio::task::spawn_blocking(move || chamada(&Cliente::new(socket).com_prazo(prazo)))
        .await
        .unwrap_or_else(|erro| Err(ErroSock::Conexao(std::io::Error::other(erro))))
}

/// `GET /api/eventos`: os eventos da interface; a conexão conta como uma aba aberta.
pub(super) async fn eventos(api: Arc<Api>, _pedido: Pedido) -> Saida {
    Ok(sse::fluxo(api.servico.eventos(), Some(&api.abas)))
}
