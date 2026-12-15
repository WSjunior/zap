//! A conta sem sessão, à espera do celular: o estado que a interface mostra (QR code, código,
//! confirmação) e os pedidos que ela faz.
//!
//! Quem abre o motor e atende os pedidos é o `zap serve`, que recebe o canal de
//! [`Conexao::nova`]; aqui ficam o estado publicado e a API (`servidor::rotas::conexao`).

use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::{mpsc, oneshot};

use zap_api::{CodigoPareamento, EstadoPareamento, Evento};
use zap_motor_contrato::ErroMotor;

use crate::eventos::Publicador;

/// Pedidos que esperam o `zap serve`; a interface faz um por clique.
const FILA_PEDIDOS: usize = 8;

/// O que a interface pede enquanto a conta não tem sessão.
#[derive(Debug)]
pub enum PedidoConexao {
    /// Começar a mandar QR codes (de novo, depois de vencidos).
    Qr,
    /// Um código para digitar no celular da conta `telefone`.
    Codigo {
        telefone: String,
        resposta: oneshot::Sender<Result<CodigoPareamento, ErroMotor>>,
    },
}

/// O estado da conexão em andamento. Clonar compartilha o mesmo estado.
#[derive(Clone)]
pub struct Conexao {
    nucleo: Arc<Nucleo>,
}

struct Nucleo {
    estado: Mutex<EstadoPareamento>,
    eventos: Publicador,
    pedidos: mpsc::Sender<PedidoConexao>,
}

impl Conexao {
    /// Uma conexão sem motor aberto, e o canal dos pedidos da interface. `desconectada` diz que a
    /// conta tinha sessão e o celular a encerrou.
    pub fn nova(desconectada: bool) -> (Self, mpsc::Receiver<PedidoConexao>) {
        let (pedidos, receptor) = mpsc::channel(FILA_PEDIDOS);
        let nucleo = Nucleo {
            estado: Mutex::new(EstadoPareamento {
                desconectada,
                ..EstadoPareamento::default()
            }),
            eventos: Publicador::default(),
            pedidos,
        };
        (
            Self {
                nucleo: Arc::new(nucleo),
            },
            receptor,
        )
    }

    /// O estado de agora.
    pub fn estado(&self) -> EstadoPareamento {
        self.travar().clone()
    }

    /// Muda o estado e o publica, se algo mudou.
    pub fn mudar(&self, mudanca: impl FnOnce(&mut EstadoPareamento)) {
        let mut estado = self.travar();
        let antes = estado.clone();
        mudanca(&mut estado);
        if *estado != antes {
            self.nucleo
                .eventos
                .publicar(Evento::Pareamento(estado.clone()));
        }
    }

    /// Fecha os fluxos de eventos desta conexão, depois do que já estava a caminho: a interface
    /// reconecta e encontra a conta conectada.
    pub fn encerrar(&self) {
        self.nucleo.eventos.encerrar();
    }

    pub(crate) fn eventos(&self) -> &Publicador {
        &self.nucleo.eventos
    }

    /// Entrega o pedido ao `zap serve`; `false` quando ele já não atende (a conta conectou ou o
    /// serviço está encerrando).
    pub(crate) async fn pedir(&self, pedido: PedidoConexao) -> bool {
        self.nucleo.pedidos.send(pedido).await.is_ok()
    }

    fn travar(&self) -> std::sync::MutexGuard<'_, EstadoPareamento> {
        // A trava só guarda o estado: um pânico no meio não o deixa pela metade.
        self.nucleo
            .estado
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}
