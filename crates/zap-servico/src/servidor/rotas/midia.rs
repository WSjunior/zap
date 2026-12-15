//! Mídia e fotos: a foto das conversas, o download e a miniatura da mídia das mensagens, o envio
//! de arquivo e a troca da foto do grupo e da conta.
//!
//! O tipo da mídia vem de quem mandou a mensagem: só os tipos de mídia conhecidos são exibidos,
//! o resto vira download, e toda resposta leva `Content-Security-Policy: sandbox`. Sem isso, um
//! contato poderia mandar uma página ou um script que rodaria na origem da interface.

use std::io::SeekFrom;
use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use tokio::io::AsyncSeekExt as _;

use crate::acoes::EnvioMidia;
use crate::fotos::{ErroFoto, LIMITE_FOTO};
use crate::midia::ErroMidia;
use crate::servidor::Api;
use crate::servidor::erros::{self, corpo_do_arquivo, valor_ou_falha};
use crate::servidor::pedido::{LIMITE_MIDIA, Pedido};

use super::Saida;

/// A política das respostas com conteúdo de fora: nada roda, nada carrega.
const SANDBOX: &str = "sandbox; default-src 'none'";

/// O cache da mídia e da miniatura: o arquivo no cache tem nome pelo hash do conteúdo e nunca
/// muda.
const CACHE_IMUTAVEL: &str = "private, max-age=31536000, immutable";

/// As imagens que a página exibe sem virar download.
const IMAGENS_SEGURAS: [&str; 4] = ["image/jpeg", "image/png", "image/webp", "image/gif"];

/// `GET /api/conversas/{jid}/foto`: a foto da conversa. A página pede com `?v=<id da foto>`:
/// quando a foto muda, a URL muda, e a resposta fica em cache por uma semana.
pub(super) async fn foto(api: Arc<Api>, pedido: Pedido) -> Saida {
    let faixa = pedido.cabecalho("range").to_owned();
    match api.fotos.foto(pedido.parametro("jid")).await {
        Ok(caminho) => {
            let mut resposta = servir_arquivo(&caminho, &faixa).await?;
            let cabecalhos = resposta.headers_mut();
            cabecalhos.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
            cabecalhos.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=604800"),
            );
            Ok(resposta)
        }
        Err(ErroFoto::SemFoto) => Err(com_cache(
            erros::texto(StatusCode::NOT_FOUND, "sem foto"),
            "private, max-age=3600",
        )),
        Err(ErroFoto::Pendente) => Err(com_cache(
            erros::texto(StatusCode::NOT_FOUND, "foto sendo buscada"),
            "no-store",
        )),
        Err(_) => Err(com_cache(
            erros::texto(StatusCode::BAD_GATEWAY, "foto indisponível"),
            "no-store",
        )),
    }
}

/// `GET /api/conversas/{jid}/mensagens/{id}/midia?reenviar=&baixar=`: o arquivo da mensagem,
/// com `Range` para o áudio e o vídeo. `reenviar=1` pede ao celular a mídia que saiu do
/// servidor; `baixar=1` força o download.
pub(super) async fn midia(api: Arc<Api>, pedido: Pedido) -> Saida {
    let reenviar = pedido.consulta("reenviar") == "1";
    let baixar = pedido.consulta("baixar") == "1";
    let faixa = pedido.cabecalho("range").to_owned();
    let arquivo = api
        .midias
        .obter(pedido.parametro("jid"), pedido.parametro("id"), reenviar)
        .await
        .map_err(|erro| match erro {
            ErroMidia::SemMidia => erros::falhar(StatusCode::NOT_FOUND, "mensagem sem mídia"),
            ErroMidia::Indisponivel => erros::falhar(StatusCode::GONE, "Mídia indisponível"),
            erro => {
                log::warn!("mídia indisponível: {erro}");
                erros::falhar(StatusCode::BAD_GATEWAY, "não foi possível baixar a mídia")
            }
        })?;
    let (tipo, exibivel) = tipo_seguro(&arquivo.mime);
    let mut resposta = servir(tokio::fs::File::from_std(arquivo.arquivo), &faixa).await?;
    let cabecalhos = resposta.headers_mut();
    cabecalhos.insert(header::CONTENT_TYPE, valor(tipo));
    cabecalhos.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(SANDBOX),
    );
    cabecalhos.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(CACHE_IMUTAVEL),
    );
    if baixar || !exibivel {
        let nome = if arquivo.nome.is_empty() {
            "arquivo"
        } else {
            arquivo.nome.as_str()
        };
        cabecalhos.insert(
            header::CONTENT_DISPOSITION,
            valor(&format!(
                "attachment; filename*=UTF-8''{}",
                escapar_caminho(nome)
            )),
        );
    }
    Ok(resposta)
}

/// `GET /api/conversas/{jid}/mensagens/{id}/miniatura`: a miniatura guardada na mensagem, só
/// quando o conteúdo é uma das imagens seguras.
pub(super) async fn miniatura(api: Arc<Api>, pedido: Pedido) -> Saida {
    let dados = api
        .midias
        .miniatura(pedido.parametro("jid"), pedido.parametro("id"))
        .await;
    imagem_segura(dados)
}

/// `GET /api/conversas/{jid}/mensagens/{id}/previa`: o quadro nítido do vídeo, tirado do começo do
/// arquivo.
pub(super) async fn previa(api: Arc<Api>, pedido: Pedido) -> Saida {
    let dados = api
        .midias
        .previa(pedido.parametro("jid"), pedido.parametro("id"))
        .await
        .ok_or_else(erros::nao_encontrado)?;
    imagem_segura(dados)
}

/// A resposta com a imagem, quando o conteúdo é mesmo uma das seguras.
fn imagem_segura(dados: Vec<u8>) -> Saida {
    let tipo = tipo_da_imagem(&dados).filter(|tipo| IMAGENS_SEGURAS.contains(tipo));
    let Some(tipo) = tipo else {
        return Err(erros::nao_encontrado());
    };
    let mut resposta = Response::new(Body::from(dados));
    let cabecalhos = resposta.headers_mut();
    cabecalhos.insert(header::CONTENT_TYPE, HeaderValue::from_static(tipo));
    cabecalhos.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(SANDBOX),
    );
    cabecalhos.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(CACHE_IMUTAVEL),
    );
    Ok(resposta)
}

/// `POST /api/conversas/{jid}/midia?tipo=&nome=&legenda=&citaId=&mime=`: o arquivo cru no
/// corpo. O tipo MIME é o do `Content-Type`, ou o do `?mime=` quando vem.
pub(super) async fn enviar(api: Arc<Api>, pedido: Pedido) -> Saida {
    let jid = pedido.parametro("jid").to_owned();
    let mime = match pedido.consulta("mime") {
        "" => tipo_base(pedido.cabecalho("content-type")).unwrap_or_default(),
        mime => mime.to_owned(),
    };
    let tipo = pedido.consulta("tipo").to_owned();
    let nome = pedido.consulta("nome").to_owned();
    let legenda = pedido.consulta("legenda").to_owned();
    let cita_id = pedido.consulta("citaId").to_owned();
    let dados = pedido.bytes(LIMITE_MIDIA).await.map_err(|_| {
        erros::falhar(
            StatusCode::PAYLOAD_TOO_LARGE,
            "arquivo grande demais (máximo de 100 MB)",
        )
    })?;
    let envio = EnvioMidia {
        tipo,
        mime,
        nome,
        legenda,
        cita_id,
        dados,
    };
    Ok(valor_ou_falha(api.acoes.enviar_midia(&jid, envio).await))
}

/// `POST /api/conversas/{jid}/grupo/foto`: a imagem crua no corpo vira a foto do grupo.
pub(super) async fn foto_do_grupo(api: Arc<Api>, pedido: Pedido) -> Saida {
    let jid = pedido.parametro("jid").to_owned();
    let dados = ler_imagem(pedido).await?;
    Ok(ok_da_foto(api.fotos.definir_foto_grupo(&jid, dados).await))
}

/// `POST /api/conversas/{jid}/grupo/foto/remover`.
pub(super) async fn remover_foto_do_grupo(api: Arc<Api>, pedido: Pedido) -> Saida {
    Ok(ok_da_foto(
        api.fotos.remover_foto_grupo(pedido.parametro("jid")).await,
    ))
}

/// `POST /api/perfil/foto`: a imagem crua no corpo vira a foto da conta.
pub(super) async fn foto_do_perfil(api: Arc<Api>, pedido: Pedido) -> Saida {
    let dados = ler_imagem(pedido).await?;
    Ok(ok_da_foto(api.fotos.definir_foto_perfil(dados).await))
}

/// `{"ok": true}`, ou a falha da foto.
fn ok_da_foto(resultado: Result<(), ErroFoto>) -> Response {
    match resultado {
        Ok(()) => erros::ok(),
        Err(erro) => erros::falha_da_foto(&erro),
    }
}

/// A imagem crua do corpo, até [`LIMITE_FOTO`]. O tipo vem do conteúdo, não do cabeçalho: só
/// imagem vai para o preparo.
async fn ler_imagem(pedido: Pedido) -> Result<Vec<u8>, Response> {
    let dados = pedido.bytes(LIMITE_FOTO).await.map_err(|_| {
        erros::falhar(
            StatusCode::PAYLOAD_TOO_LARGE,
            "imagem grande demais (máximo de 20 MB)",
        )
    })?;
    if tipo_da_imagem(&dados).is_none() {
        return Err(erros::falhar(StatusCode::BAD_REQUEST, "escolha uma imagem"));
    }
    Ok(dados)
}

/// O tipo da imagem pela assinatura dos primeiros bytes do conteúdo; `None` quando não é imagem.
fn tipo_da_imagem(dados: &[u8]) -> Option<&'static str> {
    let comeca = |assinatura: &[u8]| dados.starts_with(assinatura);
    if comeca(b"\x00\x00\x01\x00") || comeca(b"\x00\x00\x02\x00") {
        Some("image/x-icon")
    } else if comeca(b"BM") {
        Some("image/bmp")
    } else if comeca(b"GIF87a") || comeca(b"GIF89a") {
        Some("image/gif")
    } else if dados.len() >= 14 && comeca(b"RIFF") && &dados[8..14] == b"WEBPVP" {
        Some("image/webp")
    } else if comeca(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if comeca(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else {
        None
    }
}

/// O tipo com que a mídia pode ser servida e se ela pode ser exibida: as imagens seguras, vídeo,
/// áudio e PDF mantêm o tipo declarado; o resto, e o tipo que nem se lê, vira
/// `application/octet-stream` para download.
fn tipo_seguro(mime: &str) -> (&str, bool) {
    match tipo_base(mime) {
        Some(base)
            if IMAGENS_SEGURAS.contains(&base.as_str())
                || base.starts_with("video/")
                || base.starts_with("audio/")
                || base == "application/pdf" =>
        {
            (mime, true)
        }
        _ => ("application/octet-stream", false),
    }
}

/// O tipo MIME sem os parâmetros, em minúsculas; `None` quando o texto não é um tipo MIME.
fn tipo_base(mime: &str) -> Option<String> {
    let mut partes = mime.split(';');
    let base = partes.next()?.trim().to_ascii_lowercase();
    let (tipo, subtipo) = base.split_once('/')?;
    if !eh_token(tipo) || !eh_token(subtipo) {
        return None;
    }
    for parametro in partes.map(str::trim).filter(|p| !p.is_empty()) {
        let (chave, _) = parametro.split_once('=')?;
        if !eh_token(chave.trim()) {
            return None;
        }
    }
    Some(base)
}

/// Um `token` do RFC 2045: não vazio, sem espaço, controle nem separador.
fn eh_token(texto: &str) -> bool {
    !texto.is_empty()
        && texto
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&c))
}

/// O nome codificado para um segmento de caminho, em `%XX` fora dos bytes permitidos.
fn escapar_caminho(texto: &str) -> String {
    let mut saida = String::with_capacity(texto.len());
    for c in texto.bytes() {
        if c.is_ascii_alphanumeric() || b"-_.~$&+:=@".contains(&c) {
            saida.push(char::from(c));
        } else {
            saida.push_str(&format!("%{c:02X}"));
        }
    }
    saida
}

/// O arquivo do caminho, com `Range`; o arquivo que sumiu é 404.
async fn servir_arquivo(caminho: &Path, faixa: &str) -> Result<Response, Response> {
    let arquivo = tokio::fs::File::open(caminho)
        .await
        .map_err(|_| erros::nao_encontrado())?;
    servir(arquivo, faixa).await
}

/// O arquivo inteiro, ou o trecho do `Range: bytes=` simples em `faixa` (206, ou 416 fora do
/// arquivo). Vários trechos num pedido servem o arquivo inteiro.
async fn servir(mut arquivo: tokio::fs::File, faixa: &str) -> Result<Response, Response> {
    let tamanho = arquivo
        .metadata()
        .await
        .map_err(|erro| erros::falhar(StatusCode::INTERNAL_SERVER_ERROR, erro.to_string()))?
        .len();
    let trecho = match faixa {
        "" => None,
        faixa => Some(trecho(faixa, tamanho).ok_or_else(|| fora_do_arquivo(tamanho))?),
    }
    .flatten();
    let (status, inicio, quantos) = match trecho {
        Some((inicio, fim)) => (StatusCode::PARTIAL_CONTENT, inicio, fim - inicio + 1),
        None => (StatusCode::OK, 0, tamanho),
    };
    if inicio > 0 {
        arquivo
            .seek(SeekFrom::Start(inicio))
            .await
            .map_err(|erro| erros::falhar(StatusCode::INTERNAL_SERVER_ERROR, erro.to_string()))?;
    }
    let mut resposta = Response::new(corpo_do_arquivo(arquivo, quantos));
    *resposta.status_mut() = status;
    let cabecalhos = resposta.headers_mut();
    cabecalhos.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    cabecalhos.insert(header::CONTENT_LENGTH, HeaderValue::from(quantos));
    if status == StatusCode::PARTIAL_CONTENT {
        cabecalhos.insert(
            header::CONTENT_RANGE,
            valor(&format!(
                "bytes {inicio}-{}/{tamanho}",
                inicio + quantos - 1
            )),
        );
    }
    Ok(resposta)
}

/// O trecho pedido em `bytes=início-fim`, `bytes=início-` ou `bytes=-últimos`, já cortado no
/// tamanho. `Some(None)` com vários trechos (serve o arquivo inteiro); `None` quando o pedido
/// é inválido ou cai fora do arquivo.
fn trecho(faixa: &str, tamanho: u64) -> Option<Option<(u64, u64)>> {
    let faixas = faixa.strip_prefix("bytes=")?;
    if faixas.contains(',') {
        return Some(None);
    }
    let (inicio, fim) = faixas.trim().split_once('-')?;
    let (inicio, fim) = (inicio.trim(), fim.trim());
    let (inicio, fim) = if inicio.is_empty() {
        let ultimos = fim.parse::<u64>().ok().filter(|n| *n > 0)?;
        (tamanho.saturating_sub(ultimos), tamanho.checked_sub(1)?)
    } else {
        let inicio = inicio.parse::<u64>().ok()?;
        let fim = match fim {
            "" => tamanho.checked_sub(1)?,
            fim => fim.parse::<u64>().ok()?.min(tamanho.checked_sub(1)?),
        };
        (inicio, fim)
    };
    (inicio < tamanho && inicio <= fim).then_some(Some((inicio, fim)))
}

/// A resposta 416 do trecho fora do arquivo.
fn fora_do_arquivo(tamanho: u64) -> Response {
    let mut resposta = erros::texto(
        StatusCode::RANGE_NOT_SATISFIABLE,
        "invalid range: failed to overlap",
    );
    resposta
        .headers_mut()
        .insert(header::CONTENT_RANGE, valor(&format!("bytes */{tamanho}")));
    resposta
}

/// A resposta com o `Cache-Control` dado.
fn com_cache(mut resposta: Response, cache: &'static str) -> Response {
    resposta
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    resposta
}

/// O texto como valor de cabeçalho; o que não é ASCII visível vira vazio (nunca acontece com o
/// que as rotas montam).
fn valor(texto: &str) -> HeaderValue {
    HeaderValue::from_str(texto).unwrap_or_else(|_| HeaderValue::from_static(""))
}
