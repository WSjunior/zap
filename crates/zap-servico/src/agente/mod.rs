//! A ponte local com o agente de uma conta de agente: as rotas `/agente/*` e o `/conta` do
//! socket dela e o que a gravação faz pelas aprovações e menções.
//!
//! Quem pode pedir vem do `conta.toml` da conta ([`FontePolitica`], relido quando muda): o dono,
//! os autorizados e os grupos autorizados. O agente só a consulta; quem a muda é a tela
//! (`POST /conta`) ou o `zap contas agente`.
//!
//! # Rotas
//!
//! A tabela [`ROTAS_AGENTE`] entra no roteador por [`Servidor::com_agente`], sobre o [`Agente`],
//! só no socket de uma conta de agente: nas outras, as rotas respondem 404. O socket é só do
//! dono da máquina (0600). O JSON sai com `Content-Type: application/json` e
//! `Cache-Control: no-store`.
//!
//! | Rota | Módulo |
//! | --- | --- |
//! | `configuracao`, `pendentes`, `assumir`, `concluir`, `iniciar`, `estado` | `fila` |
//! | `enviar`, `aprovacoes` (envio idempotente por chave) | `envio` |
//! | `midia`, `arquivo` | `midia` |
//! | `GET`/`POST /conta` | `conta` |
//! | `ligar`, `chamadas/transcricao` e o WebSocket `GET /agente/chamada` | `chamada` |
//!
//! # Envio idempotente
//!
//! Toda resposta do agente tem uma chave: a reserva é gravada como "incerta" antes do envio, e a
//! mesma chave nunca envia de novo (devolve o mesmo id quando o envio foi confirmado, e 409
//! quando não se sabe). A falha que com certeza não deixou a mensagem sair
//! ([`ErroAcao::pode_ter_saido`](crate::ErroAcao::pode_ter_saido) falso) fica gravada como
//! "falha", e o painel não a conta entre as respostas incertas.
//!
//! # Gravação
//!
//! A [`ExtensaoAgente`] trata, antes de gravar, a escolha do dono num menu de aprovação e a
//! citação de um menu e, depois, põe na fila a menção de um autorizado num grupo autorizado.

mod chamada;
mod conta;
mod envio;
mod fila;
mod gravacao;
mod midia;
mod politica;

use std::path::PathBuf;
use std::sync::Arc;

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use jiff::Timestamp;
use serde::Serialize;
use serde::de::DeserializeOwned;

use zap_api::Erro;
use zap_historico::META_AGENTE_NOME;
use zap_regras::agente::Politica;

use crate::acoes::Acoes;
use crate::chamadas::Chamadas;
use crate::midia::Midias;
use crate::servico::Servico;
use crate::servidor::pedido::{self, LIMITE_JSON, Pedido};
use crate::servidor::{Rota, Saida, Servidor, erros, rota};

pub use chamada::PonteChamadas;
pub use gravacao::ExtensaoAgente;
pub use politica::FontePolitica;

/// O nome do agente nas estatísticas de envio enquanto ele não informa outro.
const NOME_PADRAO: &str = "agente";

/// As rotas da ponte de agente.
pub(crate) const ROTAS_AGENTE: &[Rota<Agente>] = &[
    rota!(Get "/agente/configuracao", fila::configuracao),
    rota!(Get "/agente/pendentes", fila::pendentes),
    rota!(Post "/agente/assumir", fila::assumir),
    rota!(Post "/agente/concluir", fila::concluir),
    rota!(Post "/agente/iniciar", fila::iniciar),
    rota!(Post "/agente/estado", fila::estado),
    rota!(Post "/agente/enviar", envio::enviar),
    rota!(Get "/agente/aprovacoes", envio::confirmar_aprovacao),
    rota!(Post "/agente/aprovacoes", envio::enviar_aprovacao),
    rota!(Get "/agente/midia", midia::midia),
    rota!(Post "/agente/arquivo", midia::arquivo),
    rota!(Post "/agente/ligar", chamada::ligar),
    rota!(Post "/agente/chamadas/transcricao", chamada::transcricao),
    rota!(Get "/conta", fila::configuracao),
    rota!(Post "/conta", conta::gravar),
];

/// O estado das rotas da ponte: o serviço da conta de agente (com a política dela), as ações
/// que enviam, a mídia e onde fica o `conta.toml`.
pub struct Agente {
    servico: Servico,
    acoes: Acoes,
    midias: Midias,
    /// A pasta de dados (a da conta principal), onde ficam as pastas das contas.
    raiz: PathBuf,
    /// O nome da conta de agente servida.
    conta: String,
    /// As chamadas da conta e a ponte de áudio; sem elas, `/agente/ligar` responde 503.
    ligacoes: Option<chamada::Ligacoes>,
}

/// O par de cabeçalhos com que o agente prova que responde a um pedido de grupo que assumiu.
struct Escopo {
    seq: String,
    gateway: String,
}

impl Agente {
    /// As rotas da conta de agente `conta` (na pasta de dados `raiz`) sobre o serviço, as ações
    /// e a mídia dela.
    pub fn novo(
        servico: Servico,
        acoes: Acoes,
        midias: Midias,
        raiz: PathBuf,
        conta: impl Into<String>,
    ) -> Self {
        Self {
            servico,
            acoes,
            midias,
            raiz,
            conta: conta.into(),
            ligacoes: None,
        }
    }

    /// Liga as `chamadas` da conta pela `ponte` de áudio: as rotas `/agente/ligar` e o
    /// WebSocket `/agente/chamada`.
    #[must_use]
    pub fn com_chamadas(mut self, chamadas: Chamadas, ponte: PonteChamadas) -> Self {
        self.ligacoes = Some(chamada::Ligacoes { chamadas, ponte });
        self
    }

    /// A política atual da conta, ou 503 quando o `conta.toml` não vale.
    async fn politica(&self) -> Result<Politica, Response> {
        self.servico.politica().await.ok_or_else(|| {
            falhar(
                StatusCode::SERVICE_UNAVAILABLE,
                "configuração da conta de agente indisponível",
            )
        })
    }

    /// Se a resposta pode ir para `para`: a conversa direta de um autorizado ou o grupo do
    /// pedido que o agente assumiu (os cabeçalhos `X-Zap-Seq` e `X-Zap-Gateway`). Qualquer falha
    /// de leitura nega.
    async fn autoriza_resposta(&self, escopo: &Escopo, para: &str) -> bool {
        let Some(politica) = self.servico.politica().await else {
            return false;
        };
        if politica.autoriza_conversa(para) {
            return true;
        }
        let Ok(seq) = escopo.seq.parse::<i64>() else {
            return false;
        };
        let (gateway, para) = (escopo.gateway.clone(), para.to_owned());
        self.servico
            .banco()
            .ler(move |h| Ok(h.autoriza_resposta_grupo(&politica, seq, &gateway, &para)))
            .await
            .unwrap_or(false)
    }

    /// O nome que o agente informou no `iniciar`, ou o padrão.
    async fn nome(&self) -> String {
        let nome = self
            .servico
            .banco()
            .ler(|h| h.meta(META_AGENTE_NOME))
            .await
            .unwrap_or_default();
        if nome.is_empty() {
            NOME_PADRAO.to_owned()
        } else {
            nome
        }
    }

    /// O instante do relógio do serviço.
    fn agora(&self) -> Timestamp {
        self.servico.relogio().agora()
    }
}

impl Servidor {
    /// Acrescenta as rotas da ponte de agente, só no socket de uma conta de agente.
    #[must_use]
    pub fn com_agente(self, agente: Agente) -> Self {
        let ponte = agente.ligacoes.clone().map(chamada::rota_chamada);
        let servidor = self.com_rotas(ROTAS_AGENTE, Arc::new(agente));
        match ponte {
            Some(rota) => servidor.com_rota_avulsa(chamada::CAMINHO_CHAMADA, rota),
            None => servidor,
        }
    }
}

impl Escopo {
    fn do_pedido(pedido: &Pedido) -> Self {
        Self {
            seq: pedido.cabecalho("x-zap-seq").to_owned(),
            gateway: pedido.cabecalho("x-zap-gateway").to_owned(),
        }
    }
}

/// JSON sem cache.
fn responder<T: Serialize + ?Sized>(status: StatusCode, valor: &T) -> Response {
    let mut resposta = erros::json_socket(status, valor);
    resposta
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resposta
}

/// `{"erro": mensagem}` sem cache.
fn falhar(status: StatusCode, mensagem: impl Into<String>) -> Response {
    responder(
        status,
        &Erro {
            erro: mensagem.into(),
        },
    )
}

/// `{"ok": true}`.
fn ok() -> Response {
    responder(StatusCode::OK, &zap_api::RespostaOk { ok: true })
}

/// O corpo JSON até 1 MB; qualquer falha (inclusive campo desconhecido) é 400 "pedido inválido".
async fn ler<T: DeserializeOwned>(pedido: Pedido) -> Result<T, Response> {
    let invalido = || falhar(StatusCode::BAD_REQUEST, "pedido inválido");
    let corpo = pedido.bytes(LIMITE_JSON).await.map_err(|_| invalido())?;
    pedido::ler_json(&corpo).map_err(|_| invalido())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    fn rotas_da_tabela() -> BTreeSet<String> {
        ROTAS_AGENTE
            .iter()
            .map(|r| format!("{} {}", format!("{:?}", r.metodo).to_uppercase(), r.caminho))
            .collect()
    }

    #[test]
    fn agente_tabela_bate_com_o_inventario() {
        let tabela = rotas_da_tabela();
        assert_eq!(ROTAS_AGENTE.len(), tabela.len(), "rota repetida na tabela");
        assert_eq!(
            tabela,
            crate::servidor::rotas_do_inventario("Rotas da ponte de agente"),
            "a tabela difere das rotas do inventário"
        );
    }
}
