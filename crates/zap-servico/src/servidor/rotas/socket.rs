//! As rotas do socket de antes, usadas pela CLI, pelo tray, pelos agentes e pela outra conta,
//! com a automação e o `/perfil/foto`. Respondem em JSON sem `charset` nem `Cache-Control`.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use serde::Deserialize;
use wacore_binary::Jid;

use zap_api::{
    Automacao, DefinirAnonimo, EstadoAutomacao, Evento, ModoAnonimo, PedidoEnvio, RespostaEnvio,
    RespostaOk, SoJid, StatusConexao,
};

use super::Saida;
use crate::acoes::{ErroAcao, tipo_midia};
use crate::chamadas::Chamadas;
use crate::envio_unico;
use crate::servidor::erros::{self, falhar_socket, json_socket};
use crate::servidor::pedido::{LIMITE_ENVIO, LIMITE_JSON, Pedido, ler_json};
use crate::servidor::{Api, Papel, sse};

/// Corpo máximo da troca da foto de perfil dos agentes.
const LIMITE_FOTO_PERFIL: usize = 2 << 20;

/// `POST /enviar`: o envio pedido pela CLI, pelos agentes e pelos avisos. Na conta dos agentes
/// vale todo tipo e entra na estatística; nas outras, só texto. Com `chave`, sai uma vez só.
pub(super) async fn enviar(api: Arc<Api>, pedido: Pedido) -> Saida {
    let corpo = pedido.bytes(LIMITE_ENVIO).await.map_err(|erro| {
        falhar_socket(StatusCode::BAD_REQUEST, format!("pedido inválido: {erro}"))
    })?;
    let envio = ler_json::<PedidoEnvio>(&corpo);
    // O JSON cru (até o arquivo de 100 MB em base64) sai da memória antes do envio, que pode
    // levar minutos.
    drop(corpo);
    let mut envio = envio.map_err(|motivo| {
        falhar_socket(
            StatusCode::BAD_REQUEST,
            format!("pedido inválido: {motivo}"),
        )
    })?;
    if envio.tipo.is_empty() {
        "texto".clone_into(&mut envio.tipo);
    }
    if envio.origem.is_empty() {
        "manual".clone_into(&mut envio.origem);
    }
    if !envio_valido(&envio) {
        return Err(falhar_socket(
            StatusCode::BAD_REQUEST,
            "pedido de envio inválido",
        ));
    }
    if api.conta.papel() != Papel::Agente && envio.tipo != "texto" {
        return Err(falhar_socket(
            StatusCode::BAD_REQUEST,
            "envio de enquete indisponível",
        ));
    }
    if !envio.chave.is_empty() {
        let servico = api.servico.clone();
        return Ok(envio_unico::atender(&servico, envio, async move |envio| {
            despachar(&api, envio).await
        })
        .await);
    }
    despachar(&api, envio)
        .await
        .map(|resposta| json_socket(StatusCode::OK, &resposta))
        .map_err(|erro| falha_do_envio(&erro))
}

/// Envia pela conta: a de agente resolve o destino e registra a estatística; as outras mandam o
/// texto ao JID do pedido.
async fn despachar(api: &Api, envio: PedidoEnvio) -> Result<RespostaEnvio, ErroAcao> {
    if api.conta.papel() == Papel::Agente {
        return api.acoes.enviar_pedido(envio).await;
    }
    let mensagem = api
        .acoes
        .enviar_texto(&envio.para, &envio.texto, "", &envio.mencoes)
        .await?;
    Ok(RespostaEnvio {
        id: mensagem.id,
        em: api.servico.horario(mensagem.em),
    })
}

/// `GET /estatisticas`: os envios da conta de agente hoje e no total.
pub(super) async fn estatisticas(api: Arc<Api>, _pedido: Pedido) -> Saida {
    if api.conta.papel() != Papel::Agente {
        return Err(falhar_socket(
            StatusCode::SERVICE_UNAVAILABLE,
            "estatísticas indisponíveis",
        ));
    }
    let agora = api.servico.agora_local();
    match api
        .servico
        .banco()
        .ler(move |h| h.estatisticas_envios(&agora))
        .await
    {
        Ok(resumo) => Ok(json_socket(StatusCode::OK, &resumo)),
        Err(erro) => Err(falhar_socket(
            StatusCode::SERVICE_UNAVAILABLE,
            erro.to_string(),
        )),
    }
}

/// `GET /contatos?q=`: os contatos da conta de agente (o destino dos avisos).
pub(super) async fn contatos(api: Arc<Api>, pedido: Pedido) -> Saida {
    if api.conta.papel() != Papel::Agente {
        return Err(falhar_socket(
            StatusCode::SERVICE_UNAVAILABLE,
            "contatos indisponíveis",
        ));
    }
    let q = pedido.consulta("q").to_owned();
    match api
        .servico
        .banco()
        .ler(move |h| h.buscar_contatos(&q, 50))
        .await
    {
        Ok(contatos) => Ok(json_socket(
            StatusCode::OK,
            &zap_api::ListaContatos { contatos },
        )),
        Err(erro) => Err(falhar_socket(
            StatusCode::SERVICE_UNAVAILABLE,
            erro.to_string(),
        )),
    }
}

/// `GET /status`: se a conta está conectada e em dia, e quem ela é.
pub(super) async fn status(api: Arc<Api>, _pedido: Pedido) -> Saida {
    let motor = api.servico.motor();
    let texto = |jid: Option<Jid>| jid.map(|j| j.to_non_ad().to_string()).unwrap_or_default();
    Ok(json_socket(
        StatusCode::OK,
        &StatusConexao {
            conectado: motor.conectado(),
            sincronizado: api.acoes.sincronizada().await,
            jid: texto(motor.eu()),
            lid: texto(motor.meu_lid()),
            chamada: api.chamadas.as_ref().and_then(Chamadas::estado),
        },
    ))
}

/// `GET /eventos`: os eventos do tray, sem contar como aba da interface.
pub(super) async fn eventos(api: Arc<Api>, _pedido: Pedido) -> Saida {
    Ok(sse::fluxo(api.servico.eventos(), None))
}

/// `POST /lida` com `{"conversa"}`: o botão "Marcar como lida" da notificação.
pub(super) async fn lida(api: Arc<Api>, pedido: Pedido) -> Saida {
    let conversa = conversa_do_corpo(pedido).await?;
    match api.acoes.marcar_lida(&conversa).await {
        Ok(()) => Ok(json_socket(StatusCode::OK, &RespostaOk { ok: true })),
        Err(erro) => Err(falhar_socket(StatusCode::BAD_GATEWAY, erro.to_string())),
    }
}

/// `GET /anonimo`: o modo anônimo, para o menu do tray.
pub(super) async fn anonimo(api: Arc<Api>, _pedido: Pedido) -> Saida {
    Ok(json_socket(
        StatusCode::OK,
        &ModoAnonimo {
            ligado: api.acoes.modo_anonimo(),
        },
    ))
}

/// `POST /anonimo` com `{"ligado"}`: liga ou desliga o modo anônimo pelo tray.
pub(super) async fn definir_anonimo(api: Arc<Api>, pedido: Pedido) -> Saida {
    let ligado = ler_do_corpo::<DefinirAnonimo>(pedido)
        .await
        .and_then(|corpo| corpo.ligado)
        .ok_or_else(|| falhar_socket(StatusCode::BAD_REQUEST, "informe ligado"))?;
    match api.acoes.definir_modo_anonimo(ligado).await {
        Ok(()) => Ok(json_socket(StatusCode::OK, &ModoAnonimo { ligado })),
        Err(erro) => Err(falhar_socket(
            StatusCode::INTERNAL_SERVER_ERROR,
            erro.to_string(),
        )),
    }
}

/// `POST /abrir` com `{"conversa"}`: o clique na notificação pede à interface que abra a
/// conversa.
pub(super) async fn abrir(api: Arc<Api>, pedido: Pedido) -> Saida {
    let jid = conversa_do_corpo(pedido).await?;
    api.servico.eventos().publicar(Evento::Abrir(SoJid { jid }));
    Ok(json_socket(StatusCode::OK, &RespostaOk { ok: true }))
}

/// `GET /automacao`: a automação da conta e, numa conta de agente, o estado da fila dela.
pub(super) async fn automacao(api: Arc<Api>, _pedido: Pedido) -> Saida {
    let config = api
        .automacao
        .automacao()
        .await
        .map_err(|erro| falhar_socket(StatusCode::SERVICE_UNAVAILABLE, erro.to_string()))?;
    let estado = if api.conta.papel() == Papel::Agente {
        let estado = api
            .servico
            .banco()
            .ler(|h| h.estado_agente())
            .await
            .map_err(|erro| falhar_socket(StatusCode::SERVICE_UNAVAILABLE, erro.to_string()))?;
        Some(estado)
    } else {
        None
    };
    Ok(json_socket(
        StatusCode::OK,
        &EstadoAutomacao { config, estado },
    ))
}

/// `POST /automacao`: grava a automação da conta (a página manda pela conta servida).
pub(super) async fn salvar_automacao(api: Arc<Api>, pedido: Pedido) -> Saida {
    let config = ler_do_corpo::<Automacao>(pedido)
        .await
        .ok_or_else(|| falhar_socket(StatusCode::BAD_REQUEST, "configuração inválida"))?;
    match api.automacao.salvar_automacao(&config).await {
        Ok(()) => Ok(json_socket(StatusCode::OK, &RespostaOk { ok: true })),
        Err(erro) => Err(falhar_socket(StatusCode::BAD_REQUEST, erro.to_string())),
    }
}

/// `GET /perfil/foto`: a foto da conta dos agentes, com o ID dela em `X-Profile-Picture-ID`.
pub(super) async fn foto_do_perfil(api: Arc<Api>, _pedido: Pedido) -> Saida {
    let perfil = api
        .perfil
        .as_ref()
        .ok_or_else(|| erros::so_status(StatusCode::NOT_FOUND))?;
    match perfil.foto().await {
        Ok(Some(foto)) => {
            let mut resposta = Response::new(Body::from(foto.jpeg));
            let cabecalhos = resposta.headers_mut();
            cabecalhos.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
            if let Ok(id) = HeaderValue::from_str(&foto.id) {
                cabecalhos.insert("x-profile-picture-id", id);
            }
            Ok(resposta)
        }
        Ok(None) => Err(erros::so_status(StatusCode::NOT_FOUND)),
        Err(erro) => Err(erros::texto(StatusCode::BAD_GATEWAY, &erro.to_string())),
    }
}

/// `PUT /perfil/foto`: troca a foto da conta dos agentes por um JPEG quadrado de até 2 MB,
/// guardando a anterior.
pub(super) async fn trocar_foto_do_perfil(api: Arc<Api>, pedido: Pedido) -> Saida {
    let perfil = api
        .perfil
        .as_ref()
        .ok_or_else(|| erros::so_status(StatusCode::NOT_FOUND))?;
    let jpeg = pedido
        .bytes(LIMITE_FOTO_PERFIL)
        .await
        .map_err(|_| erros::texto(StatusCode::BAD_REQUEST, "foto excede 2 MB"))?;
    match perfil.trocar_foto(jpeg).await {
        Ok(salva) => Ok(json_socket(StatusCode::OK, &salva)),
        Err(ErroAcao::Invalido(motivo)) => Err(erros::texto(StatusCode::BAD_REQUEST, &motivo)),
        Err(erro @ ErroAcao::Disco(_)) => Err(erros::texto(
            StatusCode::INTERNAL_SERVER_ERROR,
            &erro.to_string(),
        )),
        Err(erro) => Err(erros::texto(StatusCode::BAD_GATEWAY, &erro.to_string())),
    }
}

/// O pedido de envio com tipo, origem, destino e conteúdo válidos: a mídia exige o arquivo e
/// aceita legenda vazia; texto e enquete exigem o texto.
fn envio_valido(envio: &PedidoEnvio) -> bool {
    let midia = tipo_midia(&envio.tipo);
    let tipo = midia || envio.tipo == "texto" || envio.tipo == "enquete";
    let origem = ["manual", "aviso", "agendamento"].contains(&envio.origem.as_str());
    let conteudo = if midia {
        !envio.arquivo.is_empty()
    } else {
        !envio.texto.is_empty()
    };
    tipo && origem && !envio.para.is_empty() && conteudo
}

/// A falha do envio: a recusa antes de enviar e a falha depois seguem o mapa das ações, para o
/// `zap-sock` saber se a mensagem com certeza não saiu.
fn falha_do_envio(erro: &ErroAcao) -> Response {
    let status = erros::status_da_acao(erro);
    if status.is_server_error() {
        log::warn!("envio pelo socket falhou: {erro}");
    }
    falhar_socket(status, erro.to_string())
}

/// A `conversa` do corpo; sem ela, 400 "informe a conversa".
async fn conversa_do_corpo(pedido: Pedido) -> Result<String, Response> {
    #[derive(Deserialize)]
    struct Corpo {
        #[serde(default)]
        conversa: String,
    }
    ler_do_corpo::<Corpo>(pedido)
        .await
        .map(|corpo| corpo.conversa)
        .filter(|conversa| !conversa.is_empty())
        .ok_or_else(|| falhar_socket(StatusCode::BAD_REQUEST, "informe a conversa"))
}

/// O corpo JSON até [`LIMITE_JSON`]; `None` quando falta ou não se lê.
async fn ler_do_corpo<T: serde::de::DeserializeOwned>(pedido: Pedido) -> Option<T> {
    let corpo = pedido.bytes(LIMITE_JSON).await.ok()?;
    ler_json(&corpo).ok()
}
