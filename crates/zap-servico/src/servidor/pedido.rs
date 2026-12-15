//! O pedido que chega a cada rota: os parâmetros do caminho, a query, os cabeçalhos e o corpo,
//! lido com o limite da rota.

use std::collections::HashMap;

use axum::body::Body;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use futures_util::StreamExt as _;
use serde::de::DeserializeOwned;

use super::erros;

/// Corpo JSON máximo das rotas `/api/*`: 1 MB.
pub(crate) const LIMITE_JSON: usize = 1 << 20;

/// Arquivo máximo do envio de mídia: 100 MB, o maior que o WhatsApp aceita.
pub(crate) const LIMITE_MIDIA: usize = 100 << 20;

/// Corpo máximo do `POST /enviar` do socket: o arquivo de 100 MB em base64, com folga para o
/// resto do pedido. O teto é largo porque o socket é só do dono.
pub(crate) const LIMITE_ENVIO: usize = LIMITE_MIDIA / 3 * 4 + LIMITE_JSON;

/// Um pedido a uma rota da tabela.
pub(crate) struct Pedido {
    parametros: HashMap<String, String>,
    consulta: Vec<(String, String)>,
    cabecalhos: HeaderMap,
    corpo: Body,
}

/// Falha ao ler o corpo.
#[derive(Debug)]
pub(crate) enum ErroCorpo {
    /// O corpo passou do limite da rota.
    Grande,
    /// A conexão caiu no meio do corpo.
    Leitura(String),
}

impl Pedido {
    pub(crate) fn novo(
        parametros: HashMap<String, String>,
        consulta: Vec<(String, String)>,
        cabecalhos: HeaderMap,
        corpo: Body,
    ) -> Self {
        Self {
            parametros,
            consulta,
            cabecalhos,
            corpo,
        }
    }

    /// O parâmetro do caminho (`{jid}`, `{id}`), já decodificado; vazio sem ele.
    pub(crate) fn parametro(&self, nome: &str) -> &str {
        self.parametros.get(nome).map_or("", String::as_str)
    }

    /// O primeiro valor do campo da query, já decodificado; vazio sem ele.
    pub(crate) fn consulta(&self, nome: &str) -> &str {
        self.consulta
            .iter()
            .find(|(campo, _)| campo == nome)
            .map_or("", |(_, valor)| valor.as_str())
    }

    /// O valor do cabeçalho em texto; vazio sem ele.
    pub(crate) fn cabecalho(&self, nome: &str) -> &str {
        self.cabecalhos
            .get(nome)
            .and_then(|valor| valor.to_str().ok())
            .unwrap_or_default()
    }

    /// O corpo inteiro, até `limite` bytes. A memória é reservada pelo `Content-Length`, até o
    /// limite, para o arquivo grande não ser copiado a cada vez que o buffer cresce.
    pub(crate) async fn bytes(self, limite: usize) -> Result<Vec<u8>, ErroCorpo> {
        let previsto = self
            .cabecalho("content-length")
            .parse::<usize>()
            .map_or(0, |tamanho| tamanho.min(limite));
        ler_corpo(self.corpo, limite, previsto).await
    }

    /// O corpo JSON de uma rota `/api/*`, até [`LIMITE_JSON`]. A falha já vem respondida com 400
    /// "pedido inválido: ...", inclusive a do corpo grande.
    pub(crate) async fn json<T: DeserializeOwned>(self) -> Result<T, Response> {
        match self.bytes(LIMITE_JSON).await {
            Ok(corpo) => ler_json(&corpo).map_err(|motivo| {
                erros::falhar(
                    StatusCode::BAD_REQUEST,
                    format!("pedido inválido: {motivo}"),
                )
            }),
            Err(erro) => Err(erros::falhar(
                StatusCode::BAD_REQUEST,
                format!("pedido inválido: {erro}"),
            )),
        }
    }
}

impl std::fmt::Display for ErroCorpo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Grande => f.write_str("http: request body too large"),
            Self::Leitura(motivo) => f.write_str(motivo),
        }
    }
}

/// Lê o JSON do corpo; o corpo vazio ou só de espaços falha com `EOF`.
pub(crate) fn ler_json<T: DeserializeOwned>(corpo: &[u8]) -> Result<T, String> {
    if corpo.iter().all(u8::is_ascii_whitespace) {
        return Err("EOF".to_owned());
    }
    serde_json::from_slice(corpo).map_err(|erro| erro.to_string())
}

async fn ler_corpo(corpo: Body, limite: usize, previsto: usize) -> Result<Vec<u8>, ErroCorpo> {
    let mut fluxo = corpo.into_data_stream();
    let mut lido = Vec::with_capacity(previsto);
    while let Some(pedaco) = fluxo.next().await {
        let pedaco = pedaco.map_err(|erro| ErroCorpo::Leitura(erro.to_string()))?;
        if lido.len() + pedaco.len() > limite {
            return Err(ErroCorpo::Grande);
        }
        lido.extend_from_slice(&pedaco);
    }
    Ok(lido)
}
