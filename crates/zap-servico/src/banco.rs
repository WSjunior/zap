//! Acesso ao histórico, que é síncrono, a partir das tarefas assíncronas do serviço.

use std::sync::Arc;

use zap_historico::{ErroHistorico, Historico};

use crate::erro::ErroServico;
use crate::tarefa::bloqueio;

/// O histórico de uma conta, chamado fora das threads do runtime.
///
/// O `zap-historico` guarda uma conexão por [`Historico`], atrás de uma trava, e cada chamada faz
/// I/O de disco: rodar direto numa tarefa seguraria a thread do runtime. Cada chamada vai para o
/// pool de bloqueio do tokio (`spawn_blocking`); o que precisa sair junto (o lote de mensagens,
/// com os contatos e as conversas dele) vai numa chamada só.
///
/// São duas conexões do mesmo banco: [`Banco::usar`] grava pela de escrita, e [`Banco::ler`] lê
/// pela só de leitura, que não espera um lote grande terminar (ver [`crate::Servico::novo`]).
#[derive(Clone)]
pub(crate) struct Banco {
    escrita: Arc<Historico>,
    leitura: Arc<Historico>,
}

impl Banco {
    pub(crate) fn novo(escrita: Arc<Historico>, leitura: Arc<Historico>) -> Self {
        Self { escrita, leitura }
    }

    /// Roda `f` com a conexão de escrita numa thread de bloqueio e devolve o resultado. Leitura
    /// que decide uma gravação também vem por aqui.
    ///
    /// Um pânico dentro de `f` continua na tarefa que chamou, como se `f` rodasse nela.
    pub(crate) async fn usar<T, F>(&self, f: F) -> Result<T, ErroServico>
    where
        T: Send + 'static,
        F: FnOnce(&Historico) -> Result<T, ErroHistorico> + Send + 'static,
    {
        rodar(Arc::clone(&self.escrita), f).await
    }

    /// Como [`Banco::usar`], com a conexão só de leitura: vê o último commit.
    pub(crate) async fn ler<T, F>(&self, f: F) -> Result<T, ErroServico>
    where
        T: Send + 'static,
        F: FnOnce(&Historico) -> Result<T, ErroHistorico> + Send + 'static,
    {
        rodar(Arc::clone(&self.leitura), f).await
    }
}

async fn rodar<T, F>(historico: Arc<Historico>, f: F) -> Result<T, ErroServico>
where
    T: Send + 'static,
    F: FnOnce(&Historico) -> Result<T, ErroHistorico> + Send + 'static,
{
    match bloqueio(move || f(&historico)).await {
        Some(resultado) => resultado.map_err(ErroServico::from),
        None => Err(ErroServico::Cancelada),
    }
}
