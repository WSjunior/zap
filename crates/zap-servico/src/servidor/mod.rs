//! Servidor HTTP/1.1 e SSE da API no socket Unix da conta, com a trava de instância única.
//!
//! Todas as rotas `/api/*`, as rotas do socket (`/enviar`, `/status`,
//! `/eventos`...) e o `/perfil/foto` dos agentes ficam no mesmo socket (contrato 3 do plano). A
//! permissão 0600 do socket é a autenticação: nenhuma rota pede cookie.
//!
//! # Tabelas de rotas
//!
//! O roteador sai de tabelas constantes de [`Rota`] (método, caminho, função), uma por área com
//! estado próprio. A da API é a `ROTAS`, sobre a [`Api`]. As rotas da ponte de agente
//! (`/agente/*` e `/conta`) entram como tabela própria, sobre o próprio estado: `ROTAS_AGENTE`,
//! feita com a macro `rota!`, ligada por `Servidor::com_agente` sobre [`Servidor::com_rotas`]. O
//! teste de cada tabela compara as rotas dela com a seção correspondente do inventário
//! (`docs/porte/inventario.md`), nos dois sentidos.
//!
//! O mapa de erros e a leitura do corpo ficam em `erros` e `pedido`, para as tabelas dessas tarefas
//! responderem igual.
//!
//! # Conta sem sessão
//!
//! Sem sessão, o mesmo socket atende só a conexão da conta ([`Servidor::de_conexao`]): estado,
//! eventos, QR code e código.
//!
//! # Rotas que ficaram de fora
//!
//! Descartadas com a página web (ADR 0002): `GET /` (a página embutida), `GET /entrar` (token de
//! uso único e cookie), `POST /entrada` do socket (URL de entrada na página) e a proteção da porta
//! TCP (Host, Origin, Content-Type simples, cabeçalhos de segurança da página).
//!
//! # Mapa de erros
//!
//! Cada [`ErroAcao`](crate::ErroAcao) vira um status (`erros::status_da_acao`): recusa antes do
//! envio em 4xx, falha depois de o pedido sair em 5xx e a decisão de interação incerta em 409.

mod foco;
mod rotas;
mod socket;
mod sse;

pub(crate) mod erros;
pub(crate) mod pedido;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use axum::Router;
use axum::response::Response;
use axum::routing::MethodRouter;

use zap_regras::contas;

use crate::acoes::{Acoes, PerfilAgentes};
use crate::agenda::Agendador;
use crate::automacao::AutomacaoConversas;
use crate::chamadas::Chamadas;
use crate::conexao::Conexao;
use crate::fotos::Fotos;
use crate::midia::Midias;
use crate::servico::Servico;

pub use socket::{ErroSocket, Escuta, Trava, travar_instancia};

#[cfg(test)]
pub(crate) use rotas::rotas_do_inventario;
pub(crate) use rotas::{Metodo, Rota, Saida, rota};

use foco::Foco;
use sse::Abas;

/// O papel da conta servida: decide as rotas que só uma delas tem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Papel {
    /// A conta principal: a agenda de todas as contas; o envio do socket é só de texto.
    Principal,
    /// Uma conta de agente (marcada no `conta.toml`): a ponte de agente, os avisos e a
    /// estatística de envios.
    Agente,
    /// Outra conta da pessoa: as mesmas rotas da principal, sem a agenda.
    Comum,
}

/// A conta servida pelo socket: o nome (como na CLI e no `contas::pasta`) e o papel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conta {
    nome: String,
    papel: Papel,
}

/// O que as rotas da 5.4 usam: as ações, a automação, a mídia, as fotos, a agenda e a foto de
/// perfil dos agentes de uma conta, mais as pastas e o foco da janela.
pub struct Api {
    servico: Servico,
    acoes: Acoes,
    automacao: AutomacaoConversas,
    midias: Midias,
    fotos: Fotos,
    agenda: Option<Agendador>,
    perfil: Option<PerfilAgentes>,
    conta: Conta,
    /// A pasta de dados (a da conta principal), onde ficam as pastas das outras contas.
    raiz: PathBuf,
    /// A pasta da conta servida: mídia, fotos, histórico e sessão.
    pasta: PathBuf,
    foco: Foco,
    abas: Abas,
    /// O celular ainda manda o histórico da conta recém-conectada.
    recebendo: Arc<AtomicBool>,
    /// As chamadas da conta, para o `GET /status`.
    chamadas: Option<Chamadas>,
}

/// O roteador da API: as rotas da 5.4 e as tabelas acrescentadas pelas tarefas seguintes.
pub struct Servidor {
    rotas: BTreeMap<&'static str, MethodRouter>,
    /// A resposta do caminho sem rota.
    sem_rota: fn() -> Response,
}

impl Conta {
    /// A conta principal.
    pub fn principal() -> Self {
        Self {
            nome: contas::PESSOAL.to_owned(),
            papel: Papel::Principal,
        }
    }

    /// A conta `nome` com o `papel` (a vazia é a principal).
    pub fn nova(nome: &str, papel: Papel) -> Self {
        Self {
            nome: if nome.is_empty() {
                contas::PESSOAL.to_owned()
            } else {
                nome.to_owned()
            },
            papel,
        }
    }

    /// O nome da conta, como na CLI e no `contas::pasta`.
    pub fn nome(&self) -> &str {
        &self.nome
    }

    /// O papel da conta.
    pub fn papel(&self) -> Papel {
        self.papel
    }
}

impl Api {
    /// A API da `conta` sobre o serviço e as áreas dele; `raiz` é a pasta de dados (a da conta
    /// pessoal). Começa sem agenda e sem a foto de perfil dos agentes: [`Api::com_agenda`] e
    /// [`Api::com_perfil`] as acrescentam.
    ///
    /// # Panics
    ///
    /// Fora de um runtime tokio: o foco da janela sobe uma tarefa própria que manda a presença.
    pub fn nova(
        servico: Servico,
        acoes: Acoes,
        automacao: AutomacaoConversas,
        midias: Midias,
        fotos: Fotos,
        conta: Conta,
        raiz: PathBuf,
    ) -> Self {
        let pasta = contas::pasta(&raiz, conta.nome()).unwrap_or_else(|_| raiz.clone());
        let foco = Foco::novo(acoes.clone(), servico.eventos().clone());
        let abas = Abas::novas(foco.clone());
        Self {
            servico,
            acoes,
            automacao,
            midias,
            fotos,
            agenda: None,
            perfil: None,
            conta,
            raiz,
            pasta,
            foco,
            abas,
            recebendo: Arc::default(),
            chamadas: None,
        }
    }

    /// Mostra em `/api/estado` que o celular ainda manda o histórico, enquanto `recebendo` valer.
    #[must_use]
    pub fn com_historico_chegando(mut self, recebendo: Arc<AtomicBool>) -> Self {
        self.recebendo = recebendo;
        self
    }

    /// Liga as rotas da agenda (`/api/agendamentos`); sem ela, a lista vem vazia e as outras
    /// respondem 503.
    #[must_use]
    pub fn com_agenda(mut self, agenda: Agendador) -> Self {
        self.agenda = Some(agenda);
        self
    }

    /// Mostra a chamada em andamento no `GET /status`.
    #[must_use]
    pub fn com_chamadas(mut self, chamadas: Chamadas) -> Self {
        self.chamadas = Some(chamadas);
        self
    }

    /// Liga o `GET` e o `PUT /perfil/foto` da conta de agente; sem ele, as duas respondem 404.
    #[must_use]
    pub fn com_perfil(mut self, perfil: PerfilAgentes) -> Self {
        self.perfil = Some(perfil);
        self
    }
}

impl Servidor {
    /// O roteador com as rotas da 5.4 sobre a `api`.
    pub fn novo(api: Api) -> Self {
        Self {
            rotas: BTreeMap::new(),
            // O caminho sem rota responde 404 em texto puro.
            sem_rota: erros::nao_encontrado,
        }
        .com_rotas(rotas::ROTAS, Arc::new(api))
    }

    /// O roteador da conta sem sessão: só a conexão, e 412 em todo o resto.
    pub fn de_conexao(conexao: Conexao) -> Self {
        Self {
            rotas: BTreeMap::new(),
            sem_rota: rotas::conexao::sem_conta,
        }
        .com_rotas(rotas::conexao::ROTAS_CONEXAO, Arc::new(conexao))
    }

    /// Acrescenta uma tabela de rotas sobre o próprio estado (o ponto de entrada das rotas da
    /// ponte de agente).
    ///
    /// # Panics
    ///
    /// Com o mesmo método e caminho em duas tabelas: é erro de programação, pego pelos testes.
    pub(crate) fn com_rotas<E: Send + Sync + 'static>(
        mut self,
        tabela: &'static [Rota<E>],
        estado: Arc<E>,
    ) -> Self {
        rotas::montar(&mut self.rotas, tabela, &estado);
        self
    }

    /// Acrescenta uma rota fora das tabelas (o WebSocket da ponte de áudio, que não é um
    /// pedido e resposta).
    ///
    /// # Panics
    ///
    /// Com o caminho já usado por outra rota: é erro de programação, pego pelos testes.
    pub(crate) fn com_rota_avulsa(mut self, caminho: &'static str, metodos: MethodRouter) -> Self {
        let anterior = self.rotas.insert(caminho, metodos);
        assert!(anterior.is_none(), "rota repetida: {caminho}");
        self
    }

    /// O roteador pronto, para atender no socket ([`Servidor::servir`]) ou nos testes.
    pub fn roteador(&self) -> Router {
        let sem_rota = self.sem_rota;
        self.rotas
            .iter()
            .fold(Router::new(), |roteador, (caminho, metodos)| {
                roteador.route(caminho, metodos.clone())
            })
            .fallback(move || async move { sem_rota() })
    }
}
