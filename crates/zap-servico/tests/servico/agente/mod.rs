//! Testes da ponte de agente: as rotas `/agente/*` e `/conta` pelo roteador em memória, sem
//! socket, e a gravação das aprovações, das menções e dos interativos recebidos.
//!
//! A política vem do `conta.toml` de verdade, na pasta temporária, relido pelo serviço quando
//! muda. O envio e o download são os de verdade das ações e da mídia, sobre o motor falso: os
//! testes contam as chamadas ao motor.

mod api;
mod aprovacoes;
mod conta;
mod fila;
mod gravacao;
mod grupo;
mod midia;

use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt as _;
use tempfile::TempDir;
use tokio::task::JoinHandle;
use tower::ServiceExt as _;

use zap_regras::agente::Politica;
use zap_regras::contas;
use zap_servico::{
    Agente, Api, AutomacaoConversas, Chamadas, Conta, ExtensaoAcoes, ExtensaoAgente, FontePolitica,
    Fotos, Papel, PonteChamadas, Servidor,
};

use crate::acoes::AmbienteAcoes;
use crate::apoio::politica;
use crate::rotas::{DownloadDeFoto, FotoComoVeio, Resposta, pedido};

/// O nome da conta de agente dos testes.
pub(crate) const CONTA_AGENTE: &str = "agentes";

/// As rotas de uma conta sobre o [`AmbienteAcoes`] com a [`ExtensaoAgente`] na gravação (por
/// cima da extensão das ações, como numa conta de agente).
pub(crate) struct AmbienteAgente {
    pub(crate) base: AmbienteAcoes,
    roteador: Router,
    raiz: TempDir,
}

impl AmbienteAgente {
    /// A conta de agente com o `conta.toml` do `DONO_AGENTE` e do `GRUPO_AGENTE`, sem outros
    /// autorizados.
    pub(crate) fn novo() -> Self {
        let raiz = tempfile::tempdir().expect("pasta de dados");
        std::fs::create_dir_all(contas::pasta(raiz.path(), CONTA_AGENTE).expect("pasta da conta"))
            .expect("criar a pasta da conta");
        zap_sock::gravar_conta(raiz.path(), CONTA_AGENTE, &politica(&[])).expect("conta.toml");
        let fonte = FontePolitica::da_conta(raiz.path(), CONTA_AGENTE).expect("fonte");
        let base = AmbienteAcoes::com_extensao_sobre(
            |servico| servico.com_agente(fonte),
            |s| {
                Arc::new(ExtensaoAgente::nova(
                    s.clone(),
                    Arc::new(ExtensaoAcoes::nova(s.clone())),
                ))
            },
        );
        let roteador = servidor(&base, &raiz, &Self::conta(), None).roteador();
        Self {
            base,
            roteador,
            raiz,
        }
    }

    /// A conta de agente dos testes.
    pub(crate) fn conta() -> Conta {
        Conta::nova(CONTA_AGENTE, Papel::Agente)
    }

    /// Troca as rotas pelas da `conta` sobre o mesmo banco: a principal e a comum não têm as
    /// rotas da ponte.
    pub(crate) fn remontar(&mut self, conta: &Conta) {
        self.roteador = servidor(&self.base, &self.raiz, conta, None).roteador();
    }

    /// O servidor da conta de agente com as `chamadas` ligadas pela `ponte` de áudio; o
    /// roteador em memória passa a ser o dele.
    pub(crate) fn com_chamadas(&mut self, chamadas: Chamadas, ponte: PonteChamadas) -> Servidor {
        let servidor = servidor(
            &self.base,
            &self.raiz,
            &Self::conta(),
            Some((chamadas, ponte)),
        );
        self.roteador = servidor.roteador();
        servidor
    }

    /// Regrava o `conta.toml` com o dono, os `autorizados` e o grupo dos testes.
    pub(crate) fn autorizar(&self, autorizados: &[&str]) {
        self.gravar(&politica(autorizados));
    }

    /// Regrava o `conta.toml` com a `politica`.
    pub(crate) fn gravar(&self, politica: &Politica) {
        zap_sock::gravar_conta(self.raiz.path(), CONTA_AGENTE, politica).expect("conta.toml");
    }

    /// Tira a marca de agente: a política some e a ponte nega tudo.
    pub(crate) fn desmarcar(&self) {
        zap_sock::desmarcar_conta(self.raiz.path(), CONTA_AGENTE).expect("desmarcar");
    }

    /// A pasta de dados (a da conta principal), onde fica a pasta da conta de agente.
    pub(crate) fn raiz(&self) -> PathBuf {
        self.raiz.path().to_path_buf()
    }

    /// O texto gravado no `conta.toml`.
    pub(crate) fn conta_toml(&self) -> String {
        std::fs::read_to_string(arquivo_da_conta(&self.raiz)).expect("ler conta.toml")
    }

    pub(crate) async fn get(&self, caminho: &str) -> Resposta {
        self.pedir(pedido("GET", caminho, "", Vec::new())).await
    }

    pub(crate) async fn post(&self, caminho: &str, corpo: &str) -> Resposta {
        self.pedir(pedido(
            "POST",
            caminho,
            "application/json",
            corpo.as_bytes().to_vec(),
        ))
        .await
    }

    /// `POST` com os cabeçalhos do pedido do grupo assumido (`X-Zap-Seq` e `X-Zap-Gateway`).
    pub(crate) async fn post_do_grupo(
        &self,
        caminho: &str,
        corpo: &str,
        seq: i64,
        gateway: &str,
    ) -> Resposta {
        let pedido = Request::builder()
            .method("POST")
            .uri(caminho)
            .header("content-type", "application/json")
            .header("x-zap-seq", seq.to_string())
            .header("x-zap-gateway", gateway)
            .body(Body::from(corpo.to_owned()))
            .expect("pedido");
        self.pedir(pedido).await
    }

    /// `POST` numa tarefa própria, para o teste seguir enquanto a rota espera.
    pub(crate) fn post_solto(&self, caminho: &str, corpo: &str) -> JoinHandle<Resposta> {
        let roteador = self.roteador.clone();
        let pedido = pedido(
            "POST",
            caminho,
            "application/json",
            corpo.as_bytes().to_vec(),
        );
        tokio::spawn(pedir_a(roteador, pedido))
    }

    pub(crate) async fn pedir(&self, pedido: Request<Body>) -> Resposta {
        pedir_a(self.roteador.clone(), pedido).await
    }

    /// Quantas vezes o motor enviou.
    pub(crate) fn envios(&self) -> usize {
        self.base.chamadas("enviar").len()
    }
}

/// O `pedido` ao `roteador`, com o corpo da resposta já lido.
async fn pedir_a(roteador: Router, pedido: Request<Body>) -> Resposta {
    let resposta = roteador
        .oneshot(pedido)
        .await
        .expect("o roteador não falha");
    let (partes, corpo) = resposta.into_parts();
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

/// O `conta.toml` da conta de agente.
fn arquivo_da_conta(raiz: &TempDir) -> PathBuf {
    zap_sock::arquivo_da_conta(raiz.path(), CONTA_AGENTE).expect("caminho do conta.toml")
}

/// O servidor da API da `conta` sobre o ambiente, com as rotas da ponte só na conta de agente
/// (e as chamadas, quando vierem).
fn servidor(
    base: &AmbienteAcoes,
    raiz: &TempDir,
    conta: &Conta,
    chamadas: Option<(Chamadas, PonteChamadas)>,
) -> Servidor {
    let pasta = contas::pasta(raiz.path(), conta.nome()).expect("pasta da conta");
    let servico = base.servico.clone();
    let fotos = Fotos::com(
        servico.clone(),
        pasta.join("fotos"),
        Arc::new(DownloadDeFoto),
        Arc::new(FotoComoVeio),
    );
    let automacao = AutomacaoConversas::nova(servico.clone(), base.acoes.clone());
    let api = Api::nova(
        servico.clone(),
        base.acoes.clone(),
        automacao,
        base.midias.clone(),
        fotos,
        conta.clone(),
        raiz.path().to_path_buf(),
    );
    let servidor = Servidor::novo(api);
    if conta.papel() != Papel::Agente {
        return servidor;
    }
    let mut agente = Agente::novo(
        servico,
        base.acoes.clone(),
        base.midias.clone(),
        raiz.path().to_path_buf(),
        conta.nome(),
    );
    if let Some((chamadas, ponte)) = chamadas {
        agente = agente.com_chamadas(chamadas, ponte);
    }
    servidor.com_agente(agente)
}
