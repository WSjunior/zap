//! A mídia de um pedido assumido e o envio de arquivos pelo agente.

use std::sync::Arc;
use std::time::Duration;

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use zap_api::PedidoEnvio;

use super::envio::{enviar_idempotente, nao_autorizado};
use super::{Agente, Escopo, Saida, falhar};
use crate::acoes::tipo_midia;
use crate::servidor::erros::corpo_do_arquivo;
use crate::servidor::pedido::{LIMITE_MIDIA, Pedido};
use crate::tarefa::aguardar;

/// Quanto o download da mídia de um pedido pode demorar.
const PRAZO_MIDIA: Duration = Duration::from_mins(3);

/// `GET /agente/midia?seq=&gateway=`: o arquivo da mensagem do pedido que `gateway` assumiu,
/// como anexo, até 100 MB.
pub(super) async fn midia(agente: Arc<Agente>, pedido: Pedido) -> Saida {
    let seq = pedido.consulta("seq").parse::<i64>().unwrap_or(0);
    let gateway = pedido.consulta("gateway").to_owned();
    let politica = agente.politica().await?;
    let mensagem = agente
        .servico
        .banco()
        .ler(move |h| h.mensagem_agente(&politica, seq, &gateway))
        .await
        .map_err(|_| falhar(StatusCode::FORBIDDEN, "mídia não autorizada"))?;
    let Some(info) = mensagem
        .midia
        .as_ref()
        .filter(|m| m.tamanho <= LIMITE_MIDIA as u64)
    else {
        return Err(falhar(
            StatusCode::PAYLOAD_TOO_LARGE,
            "mídia ausente ou maior que 100 MB",
        ));
    };
    let arquivo = match tokio::time::timeout(
        PRAZO_MIDIA,
        agente
            .midias
            .obter_com_prazo(&mensagem.conversa, &mensagem.id),
    )
    .await
    {
        Ok(Ok(arquivo)) => arquivo,
        Ok(Err(erro)) => return Err(falhar(StatusCode::BAD_GATEWAY, erro.to_string())),
        Err(_) => {
            return Err(falhar(
                StatusCode::BAD_GATEWAY,
                format!("o download da mídia não terminou em {PRAZO_MIDIA:?}"),
            ));
        }
    };
    let tamanho = arquivo
        .arquivo
        .metadata()
        .ok()
        .map(|m| m.len())
        .filter(|n| *n <= LIMITE_MIDIA as u64)
        .ok_or_else(|| falhar(StatusCode::PAYLOAD_TOO_LARGE, "arquivo maior que 100 MB"))?;
    let nome = match ultimo_trecho(&info.nome_arquivo).as_str() {
        "." => "anexo".to_owned(),
        nome => nome.to_owned(),
    };
    let mut resposta = Response::new(corpo_do_arquivo(
        tokio::fs::File::from_std(arquivo.arquivo),
        tamanho,
    ));
    let cabecalhos = resposta.headers_mut();
    cabecalhos.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&arquivo.mime)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    cabecalhos.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&anexo(&nome))
            .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
    );
    cabecalhos.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    cabecalhos.insert(header::CONTENT_LENGTH, HeaderValue::from(tamanho));
    Ok(resposta)
}

/// `POST /agente/arquivo?para=&tipo=&chave=&texto=&mime=&nome=`: o corpo cru é o arquivo, até
/// 100 MB, enviado uma vez só pela chave. A autorização é conferida antes e depois de ler o
/// corpo: a permissão revogada durante o upload impede o envio.
pub(super) async fn arquivo(agente: Arc<Agente>, pedido: Pedido) -> Saida {
    let escopo = Escopo::do_pedido(&pedido);
    let para = pedido.consulta("para").to_owned();
    if !agente.autoriza_resposta(&escopo, &para).await {
        return Err(nao_autorizado());
    }
    let tipo = pedido.consulta("tipo").to_owned();
    if !tipo_midia(&tipo) {
        return Err(falhar(StatusCode::BAD_REQUEST, "tipo de mídia inválido"));
    }
    let declarado = pedido.cabecalho("content-length").parse::<u64>().ok();
    if declarado.is_some_and(|n| n > LIMITE_MIDIA as u64) {
        return Err(falhar(
            StatusCode::PAYLOAD_TOO_LARGE,
            "arquivo maior que 100 MB",
        ));
    }
    let chave = pedido.consulta("chave").to_owned();
    let envio = PedidoEnvio {
        para,
        texto: pedido.consulta("texto").to_owned(),
        tipo,
        mime: pedido.consulta("mime").to_owned(),
        nome: ultimo_trecho(pedido.consulta("nome")),
        origem: "aviso".to_owned(),
        agente: agente.nome().await,
        ..PedidoEnvio::default()
    };
    let dados = match pedido.bytes(LIMITE_MIDIA).await {
        Ok(dados) if !dados.is_empty() => dados,
        _ => {
            return Err(falhar(
                StatusCode::PAYLOAD_TOO_LARGE,
                "arquivo vazio ou maior que 100 MB",
            ));
        }
    };
    // A codificação roda fora da thread assíncrona e solta o corpo lido assim que termina.
    let arquivo = aguardar(tokio::task::spawn_blocking(move || STANDARD.encode(dados))).await;
    let envio = PedidoEnvio { arquivo, ..envio };
    Ok(enviar_idempotente(&agente, &escopo, &chave, envio, None).await)
}

/// O último elemento do caminho, sem as barras do fim: vazio vira `.` e só barras vira `/`.
fn ultimo_trecho(caminho: &str) -> String {
    if caminho.is_empty() {
        return ".".to_owned();
    }
    let sem_barras = caminho.trim_end_matches('/');
    if sem_barras.is_empty() {
        return "/".to_owned();
    }
    sem_barras
        .rsplit_once('/')
        .map_or(sem_barras, |(_, ultimo)| ultimo)
        .to_owned()
}

/// `attachment; filename=...`: o nome que é token vai como está, o ASCII visível vai entre aspas
/// e o resto vai em `filename*=utf-8''` com percentuais.
fn anexo(nome: &str) -> String {
    let precisa_codificar = nome
        .bytes()
        .any(|b| !(b' '..=b'~').contains(&b) && b != b'\t');
    if precisa_codificar {
        let mut codificado = String::new();
        for b in nome.bytes() {
            if token(b) && !matches!(b, b'*' | b'\'' | b'%') {
                codificado.push(char::from(b));
            } else {
                codificado.push_str(&format!("%{b:02X}"));
            }
        }
        format!("attachment; filename*=utf-8''{codificado}")
    } else if !nome.is_empty() && nome.bytes().all(token) {
        format!("attachment; filename={nome}")
    } else {
        let mut citado = String::from("attachment; filename=\"");
        for c in nome.chars() {
            if matches!(c, '"' | '\\') {
                citado.push('\\');
            }
            citado.push(c);
        }
        citado.push('"');
        citado
    }
}

/// Byte que pode aparecer num token MIME (RFC 1521).
fn token(b: u8) -> bool {
    b > b' ' && b < 0x7f && !b"()<>@,;:\\\"/[]?=".contains(&b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_do_nome_como_o_filepath_base_do_go() {
        assert_eq!(ultimo_trecho(""), ".");
        assert_eq!(ultimo_trecho("/"), "/");
        assert_eq!(ultimo_trecho("../../etc/passwd"), "passwd");
        assert_eq!(ultimo_trecho("pasta/nota.pdf/"), "nota.pdf");
        assert_eq!(ultimo_trecho("nota.pdf"), "nota.pdf");
    }

    #[test]
    fn anexo_como_o_format_media_type_do_go() {
        assert_eq!(anexo("nota.pdf"), "attachment; filename=nota.pdf");
        assert_eq!(anexo("a b.pdf"), "attachment; filename=\"a b.pdf\"");
        assert_eq!(anexo("a\"b"), "attachment; filename=\"a\\\"b\"");
        assert_eq!(
            anexo("relatório.pdf"),
            "attachment; filename*=utf-8''relat%C3%B3rio.pdf"
        );
    }
}
