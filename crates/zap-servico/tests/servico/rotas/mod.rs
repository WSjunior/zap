//! Testes das rotas da API pelo roteador em memória, sem socket. As ações, a mídia e as fotos
//! são as de verdade, sobre o motor falso: os testes conferem as chamadas ao motor ou os efeitos
//! no histórico.

mod acoes;
mod agentes;
mod conta;
mod conversas;
mod midia;
mod socket;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request};
use axum::response::Response;
use http_body_util::BodyExt as _;
use tempfile::TempDir;
use tower::ServiceExt as _;

use zap_motor_contrato::async_trait;
use zap_regras::contas;
use zap_servico::{
    Api, AutomacaoConversas, BaixadorFoto, Chamadas, Conta, ErroBaixarFoto, ErroPreparo, Fotos,
    Midias, PreparadorFoto, Servidor,
};

use crate::acoes::AmbienteAcoes;
use crate::apoio::MotorFalso;

/// Download de foto que entrega sempre o mesmo JPEG.
pub(crate) struct DownloadDeFoto;

impl BaixadorFoto for DownloadDeFoto {
    fn baixar(&self, _url: &str, _limite: u64) -> Result<Vec<u8>, ErroBaixarFoto> {
        Ok(b"\xff\xd8\xff\xe0foto".to_vec())
    }
}

/// Preparo de foto que devolve a imagem como veio (sem o ffmpeg).
pub(crate) struct FotoComoVeio;

#[async_trait]
impl PreparadorFoto for FotoComoVeio {
    async fn preparar(&self, dados: Vec<u8>) -> Result<Vec<u8>, ErroPreparo> {
        Ok(dados)
    }
}

/// O roteador da API sobre o [`AmbienteAcoes`], com a pasta de dados numa pasta temporária.
pub(crate) struct AmbienteRotas {
    pub(crate) base: AmbienteAcoes,
    /// A pasta da conta servida (mídia, fotos, histórico e sessão).
    pub(crate) pasta: PathBuf,
    /// A pasta de dados (a raiz da conta pessoal).
    pub(crate) raiz: TempDir,
    roteador: Router,
    servidor: Option<Servidor>,
}

/// A resposta lida inteira.
pub(crate) struct Resposta {
    pub(crate) status: u16,
    pub(crate) cabecalhos: HeaderMap,
    pub(crate) corpo: Vec<u8>,
}

impl AmbienteRotas {
    /// A API da conta pessoal, sem agenda e sem a foto de perfil dos agentes.
    pub(crate) fn novo() -> Self {
        Self::sobre(AmbienteAcoes::novo(), Conta::principal(), |api, _, _| api)
    }

    /// A API da `conta` sobre o ambiente dado; `montar` acrescenta a agenda ou o perfil, com o
    /// ambiente e a pasta de dados.
    pub(crate) fn sobre(
        base: AmbienteAcoes,
        conta: Conta,
        montar: impl FnOnce(Api, &AmbienteAcoes, &Path) -> Api,
    ) -> Self {
        let raiz = tempfile::tempdir().expect("pasta de dados");
        let pasta = contas::pasta(raiz.path(), conta.nome()).expect("pasta da conta");
        let servico = base.servico.clone();
        let midias = Midias::nova(servico.clone(), pasta.join("midia"));
        let fotos = Fotos::com(
            servico.clone(),
            pasta.join("fotos"),
            Arc::new(DownloadDeFoto),
            Arc::new(FotoComoVeio),
        );
        let automacao = AutomacaoConversas::nova(servico.clone(), base.acoes.clone());
        let api = Api::nova(
            servico,
            base.acoes.clone(),
            automacao,
            midias,
            fotos,
            conta,
            raiz.path().to_path_buf(),
        );
        let api = montar(api, &base, raiz.path());
        let servidor = Servidor::novo(api);
        Self {
            base,
            pasta,
            raiz,
            roteador: servidor.roteador(),
            servidor: Some(servidor),
        }
    }

    /// Acrescenta as rotas `/chamadas/*` sobre as `chamadas` (com o `/chamadas/ligar` quando
    /// `ligar`).
    pub(crate) fn com_chamadas(mut self, chamadas: Chamadas, ligar: bool) -> Self {
        let servidor = self.servidor().com_chamadas(chamadas, ligar);
        self.roteador = servidor.roteador();
        self.servidor = Some(servidor);
        self
    }

    /// O servidor, para atender num socket de verdade (uma vez só).
    pub(crate) fn servidor(&mut self) -> Servidor {
        self.servidor.take().expect("o servidor já foi tirado")
    }

    /// O motor falso do ambiente.
    pub(crate) fn motor(&self) -> &MotorFalso {
        &self.base.motor
    }

    pub(crate) async fn get(&self, caminho: &str) -> Resposta {
        self.pedir(pedido("GET", caminho, "", Vec::new())).await
    }

    /// `POST` com corpo JSON.
    pub(crate) async fn post(&self, caminho: &str, corpo: &str) -> Resposta {
        self.pedir(pedido(
            "POST",
            caminho,
            "application/json",
            corpo.as_bytes().to_vec(),
        ))
        .await
    }

    /// Pedido com corpo cru e o tipo dado.
    pub(crate) async fn enviar(
        &self,
        metodo: &str,
        caminho: &str,
        tipo: &str,
        corpo: Vec<u8>,
    ) -> Resposta {
        self.pedir(pedido(metodo, caminho, tipo, corpo)).await
    }

    /// Pedido com cabeçalhos próprios.
    pub(crate) async fn pedir(&self, pedido: Request<Body>) -> Resposta {
        let (partes, corpo) = self.abrir(pedido).await.into_parts();
        let corpo = corpo
            .collect()
            .await
            .expect("corpo da resposta")
            .to_bytes()
            .to_vec();
        Resposta {
            status: partes.status.as_u16(),
            cabecalhos: partes.headers,
            corpo,
        }
    }

    /// A resposta sem ler o corpo (o fluxo de eventos).
    pub(crate) async fn abrir(&self, pedido: Request<Body>) -> Response {
        self.roteador
            .clone()
            .oneshot(pedido)
            .await
            .expect("o roteador não falha")
    }
}

impl Resposta {
    pub(crate) fn texto(&self) -> String {
        String::from_utf8(self.corpo.clone()).expect("corpo em UTF-8")
    }

    pub(crate) fn cabecalho(&self, nome: &str) -> &str {
        self.cabecalhos
            .get(nome)
            .map_or("", |v| v.to_str().expect("cabeçalho em texto"))
    }

    pub(crate) fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.corpo)
            .unwrap_or_else(|erro| panic!("{erro}: {}", self.texto()))
    }
}

impl std::fmt::Debug for Resposta {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} {}",
            self.status,
            String::from_utf8_lossy(&self.corpo)
        )
    }
}

/// Monta o pedido; `tipo` vazio não manda `Content-Type`.
pub(crate) fn pedido(metodo: &str, caminho: &str, tipo: &str, corpo: Vec<u8>) -> Request<Body> {
    let mut construtor = Request::builder().method(metodo).uri(caminho);
    if !tipo.is_empty() {
        construtor = construtor.header("content-type", tipo);
    }
    construtor.body(Body::from(corpo)).expect("pedido")
}
