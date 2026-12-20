//! A tabela constante das rotas da 5.4 e a montagem de uma tabela qualquer no roteador.

mod acoes;
pub(super) mod conexao;
mod conta;
mod conversas;
mod grupos;
mod midia;
mod socket;

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use axum::extract::{FromRequestParts as _, Path, Query, Request};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{MethodFilter, MethodRouter};

use zap_historico::{ErroHistorico, Historico};

use super::Api;
use super::erros;
use super::pedido::Pedido;

/// O que a função de uma rota devolve: a resposta, num futuro que pode mudar de thread.
pub(crate) type Resposta = Pin<Box<dyn Future<Output = Response> + Send>>;

/// O resultado de uma `async fn` de rota: a resposta de sucesso ou a de falha, as duas prontas.
/// O `Err` deixa a rota sair com `?` no corpo inválido.
pub(crate) type Saida = Result<Response, Response>;

/// A função de uma rota, sobre o estado `E` da tabela.
pub(crate) type Tratador<E> = fn(Arc<E>, Pedido) -> Resposta;

/// O método HTTP de uma rota.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Metodo {
    Get,
    Post,
    Put,
}

/// Uma linha da tabela de rotas: método, caminho (com `{jid}` e `{id}`) e função.
pub(crate) struct Rota<E: 'static> {
    pub(crate) metodo: Metodo,
    pub(crate) caminho: &'static str,
    pub(crate) tratar: Tratador<E>,
}

/// Uma linha da tabela a partir de uma `async fn (Arc<E>, Pedido) -> Saida`:
/// `rota!(Get "/api/estado", conta::estado)`.
macro_rules! rota {
    ($metodo:ident $caminho:literal, $tratar:path) => {
        $crate::servidor::Rota {
            metodo: $crate::servidor::Metodo::$metodo,
            caminho: $caminho,
            tratar: |estado, pedido| {
                Box::pin(async move {
                    match $tratar(estado, pedido).await {
                        Ok(resposta) | Err(resposta) => resposta,
                    }
                })
            },
        }
    };
}
pub(crate) use rota;

/// As rotas da 5.4, de toda conta conectada: as `/api/*`, as do socket (`/enviar`, `/status`,
/// `/eventos`...) e o `/perfil/foto`. O inventário (`docs/porte/inventario.md`) lista as mesmas.
pub(crate) const ROTAS: &[Rota<Api>] = &[
    rota!(Get "/api/estado", conta::estado),
    rota!(Post "/api/desconectar", conta::desconectar),
    rota!(Get "/api/conversas", conversas::conversas),
    rota!(Get "/api/conversas/{jid}", conversas::resumo),
    rota!(Get "/api/conversas/{jid}/mensagens", conversas::mensagens),
    rota!(Post "/api/conversas/{jid}/mensagens", acoes::enviar),
    rota!(Get "/api/conversas/{jid}/foto", midia::foto),
    rota!(Post "/api/conversas/{jid}/midia", midia::enviar),
    rota!(Post "/api/conversas/{jid}/lida", acoes::lida),
    rota!(Post "/api/conversas/{jid}/nao-lida", acoes::nao_lida),
    rota!(Post "/api/conversas/{jid}/abrir", acoes::abrir),
    rota!(Post "/api/conversas/{jid}/arquivar", acoes::arquivar),
    rota!(Post "/api/conversas/{jid}/fixar", acoes::fixar),
    rota!(Post "/api/conversas/{jid}/digitando", acoes::digitando),
    rota!(Post "/api/conversas/{jid}/silenciar", acoes::silenciar),
    rota!(Get "/api/conversas/{jid}/mensagens/{id}/midia", midia::midia),
    rota!(Get "/api/conversas/{jid}/mensagens/{id}/miniatura", midia::miniatura),
    rota!(Get "/api/conversas/{jid}/mensagens/{id}/previa", midia::previa),
    rota!(Get "/api/conversas/{jid}/mensagens/{id}/interacao", acoes::interacao),
    rota!(Post "/api/conversas/{jid}/mensagens/{id}/interacao", acoes::decidir),
    rota!(Post "/api/conversas/{jid}/mensagens/{id}/reagir", acoes::reagir),
    rota!(Post "/api/conversas/{jid}/mensagens/{id}/editar", acoes::editar),
    rota!(Post "/api/conversas/{jid}/mensagens/{id}/apagar", acoes::apagar),
    rota!(Post "/api/conversas/{jid}/mensagens/{id}/encaminhar", acoes::encaminhar),
    rota!(Get "/api/conversas/{jid}/grupo", grupos::grupo),
    rota!(Post "/api/conversas/{jid}/membros", grupos::membros),
    rota!(Post "/api/conversas/{jid}/contatos", acoes::enviar_contatos),
    rota!(Post "/api/conversas/{jid}/grupo/nome", grupos::renomear),
    rota!(Post "/api/conversas/{jid}/grupo/descricao", grupos::descrever),
    rota!(Post "/api/conversas/{jid}/grupo/foto", midia::foto_do_grupo),
    rota!(Post "/api/conversas/{jid}/grupo/foto/remover", midia::remover_foto_do_grupo),
    rota!(Post "/api/conversas/{jid}/sair", grupos::sair),
    rota!(Post "/api/grupos", grupos::criar),
    rota!(Get "/api/convites", grupos::previa_convite),
    rota!(Post "/api/convites/entrar", grupos::entrar_por_link),
    rota!(Get "/api/busca", conversas::buscar),
    rota!(Get "/api/comunidades/{jid}", conversas::comunidade),
    rota!(Get "/api/conversas/{jid}/midias", conversas::midias),
    rota!(Get "/api/conversas/{jid}/contato", conta::contato),
    rota!(Post "/api/marcar-todas", acoes::marcar_todas),
    rota!(Post "/api/conversas/{jid}/mensagens/{id}/favoritar", acoes::favoritar_mensagem),
    rota!(Get "/api/favoritas", conversas::favoritas),
    rota!(Post "/api/conversas/{jid}/favorita", acoes::favorita),
    rota!(Post "/api/conversas/{jid}/limpar", acoes::limpar),
    rota!(Post "/api/conversas/{jid}/anteriores", acoes::anteriores),
    rota!(Post "/api/conversas/{jid}/apagar", acoes::apagar_conversa),
    rota!(Post "/api/conversas/{jid}/temporarias", acoes::temporarias),
    rota!(Get "/api/conversas/{jid}/convite", grupos::convite),
    rota!(Get "/api/bloqueados", conta::bloqueados),
    rota!(Post "/api/bloqueados", conta::bloquear),
    rota!(Post "/api/anonimo", conta::anonimo),
    rota!(Get "/api/numero", conta::numero),
    rota!(Get "/api/perfil", conta::perfil),
    rota!(Post "/api/perfil", conta::definir_perfil),
    rota!(Post "/api/perfil/foto", midia::foto_do_perfil),
    rota!(Get "/api/privacidade", conta::privacidade),
    rota!(Post "/api/privacidade", conta::definir_privacidade),
    rota!(Post "/api/conversas/{jid}/grupo/config", grupos::configurar),
    rota!(Get "/api/conversas/{jid}/mensagens/{id}/recibos", conversas::recibos),
    rota!(Get "/api/status", conversas::status),
    rota!(Get "/api/canais", conversas::canais),
    rota!(Get "/api/agendamentos", conta::agendamentos),
    rota!(Post "/api/agendamentos", conta::salvar_agendamento),
    rota!(Post "/api/agendamentos/{id}/apagar", conta::apagar_agendamento),
    rota!(Post "/api/agendamentos/{id}/enviar", conta::enviar_agendamento),
    rota!(Get "/api/armazenamento", conta::armazenamento),
    rota!(Post "/api/armazenamento/limpar-midia", conta::limpar_midia),
    rota!(Post "/api/conversas/{jid}/enquete", acoes::enquete),
    rota!(Post "/api/conversas/{jid}/mensagens/{id}/votar", acoes::votar),
    rota!(Post "/api/foco", conversas::foco),
    rota!(Get "/api/contatos", conversas::contatos),
    rota!(Get "/api/eventos", conversas::eventos),
    rota!(Post "/enviar", socket::enviar),
    rota!(Get "/estatisticas", socket::estatisticas),
    rota!(Get "/contatos", socket::contatos),
    rota!(Get "/status", socket::status),
    rota!(Get "/eventos", socket::eventos),
    rota!(Post "/lida", socket::lida),
    rota!(Get "/anonimo", socket::anonimo),
    rota!(Post "/anonimo", socket::definir_anonimo),
    rota!(Post "/abrir", socket::abrir),
    rota!(Get "/automacao", socket::automacao),
    rota!(Post "/automacao", socket::salvar_automacao),
    rota!(Get "/perfil/foto", socket::foto_do_perfil),
    rota!(Put "/perfil/foto", socket::trocar_foto_do_perfil),
];

impl Metodo {
    fn filtro(self) -> MethodFilter {
        match self {
            Self::Get => MethodFilter::GET,
            Self::Post => MethodFilter::POST,
            Self::Put => MethodFilter::PUT,
        }
    }
}

/// Acrescenta as rotas da `tabela` ao mapa de caminho em métodos, cada uma sobre o `estado`.
///
/// # Panics
///
/// Com o mesmo método e caminho já no mapa (o `MethodRouter::on` do axum recusa).
pub(crate) fn montar<E: Send + Sync + 'static>(
    rotas: &mut BTreeMap<&'static str, MethodRouter>,
    tabela: &'static [Rota<E>],
    estado: &Arc<E>,
) {
    for rota in tabela {
        let estado = Arc::clone(estado);
        let tratar = rota.tratar;
        let com_parametros = rota.caminho.contains('{');
        let atender = move |pedido: Request| async move {
            match preparar(pedido, com_parametros).await {
                Ok(pedido) => tratar(estado, pedido).await,
                Err(resposta) => resposta,
            }
        };
        let metodos = rotas.remove(rota.caminho).unwrap_or_default();
        rotas.insert(rota.caminho, metodos.on(rota.metodo.filtro(), atender));
    }
}

/// Uma consulta ao histórico pela conexão de leitura; a falha já vem respondida com 500 e a
/// mensagem do erro.
pub(crate) async fn ler<T, F>(api: &Api, consulta: F) -> Result<T, Response>
where
    T: Send + 'static,
    F: FnOnce(&Historico) -> Result<T, ErroHistorico> + Send + 'static,
{
    api.servico
        .banco()
        .ler(consulta)
        .await
        .map_err(|erro| erros::falhar(StatusCode::INTERNAL_SERVER_ERROR, erro.to_string()))
}

/// Separa os parâmetros do caminho e a query do pedido do axum.
async fn preparar(pedido: Request, com_parametros: bool) -> Result<Pedido, Response> {
    let (mut partes, corpo) = pedido.into_parts();
    let parametros = if com_parametros {
        Path::<HashMap<String, String>>::from_request_parts(&mut partes, &())
            .await
            .map_err(|erro| erros::texto(StatusCode::BAD_REQUEST, &erro.body_text()))?
            .0
    } else {
        HashMap::new()
    };
    let consulta = Query::<Vec<(String, String)>>::try_from_uri(&partes.uri)
        .map(|q| q.0)
        .unwrap_or_default();
    Ok(Pedido::novo(parametros, consulta, partes.headers, corpo))
}

/// As rotas (`` `MÉTODO /caminho` `` na primeira coluna) da seção `## {secao}` do inventário
/// versionado, `docs/porte/inventario.md`, para os testes que conferem as tabelas contra ele.
///
/// # Panics
///
/// Sem a seção no inventário.
#[cfg(test)]
pub(crate) fn rotas_do_inventario(secao: &str) -> std::collections::BTreeSet<String> {
    const INVENTARIO: &str = include_str!("../../../../../docs/porte/inventario.md");
    let titulo = format!("## {secao}");
    assert!(
        INVENTARIO.lines().any(|linha| linha == titulo),
        "o inventário não tem a seção {titulo:?}"
    );
    INVENTARIO
        .lines()
        .skip_while(|linha| *linha != titulo)
        .skip(1)
        .take_while(|linha| !linha.starts_with("## "))
        .filter_map(|linha| {
            let item = linha.split('|').nth(1)?.trim();
            let item = item.strip_prefix('`')?.strip_suffix('`')?;
            let (metodo, caminho) = item.split_once(' ')?;
            (["GET", "POST", "PUT"].contains(&metodo) && caminho.starts_with('/'))
                .then(|| item.to_owned())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// As rotas da tabela `ROTAS`, como `MÉTODO /caminho`.
    fn rotas_da_tabela() -> BTreeSet<String> {
        ROTAS
            .iter()
            .map(|r| format!("{} {}", format!("{:?}", r.metodo).to_uppercase(), r.caminho))
            .collect()
    }

    #[test]
    fn rota_tabela_bate_com_o_inventario() {
        let tabela = rotas_da_tabela();
        assert_eq!(ROTAS.len(), tabela.len(), "rota repetida na tabela");

        let inventario = rotas_do_inventario("Rotas do socket");
        assert_eq!(
            tabela.difference(&inventario).collect::<Vec<_>>(),
            Vec::<&String>::new(),
            "na tabela e não no inventário"
        );
        assert_eq!(
            inventario.difference(&tabela).collect::<Vec<_>>(),
            Vec::<&String>::new(),
            "no inventário e não na tabela"
        );
    }

    /// Uma rota da tabela extra.
    async fn extra(_estado: Arc<()>, _pedido: Pedido) -> Saida {
        Ok(erros::so_status(StatusCode::NO_CONTENT))
    }

    /// Uma tabela acrescentada por [`Servidor::com_rotas`], como a da ponte de agente.
    const EXTRAS: &[Rota<()>] = &[rota!(Post "/extra", extra)];

    /// A rota de uma tabela extra atende no mesmo roteador.
    #[tokio::test]
    async fn rota_de_tabela_extra_atende_no_roteador() {
        use tower::ServiceExt as _;

        let servidor = crate::servidor::Servidor {
            sem_rota: erros::nao_encontrado,
            rotas: BTreeMap::new(),
        }
        .com_rotas(EXTRAS, Arc::new(()));

        let resposta = servidor
            .roteador()
            .oneshot(
                axum::http::Request::post("/extra")
                    .header("content-type", "application/json")
                    .body(axum::body::Body::empty())
                    .expect("pedido"),
            )
            .await
            .expect("resposta");

        assert_eq!(resposta.status().as_u16(), 204);
    }
}
