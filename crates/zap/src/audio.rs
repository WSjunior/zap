//! O áudio das ligações da conta de pessoa: o microfone e o alto-falante padrão do sistema.

use std::sync::{Mutex, PoisonError};

use zap_audio::SessaoAudio;
use zap_historico::SituacaoChamada;
use zap_motor_contrato::{CanaisAudio, ChamadaRecebida, async_trait};
use zap_servico::{Entrada, PontaAudio, SemAudio};

/// A ponta de áudio da conta de pessoa: toca as chamadas de voz 1:1 como a [`SemAudio`] e, ao
/// atender ou ligar, abre o microfone e o alto-falante do sistema.
#[derive(Debug, Default)]
pub(crate) struct AudioDoSistema {
    /// O áudio da chamada em andamento; uma por conta.
    sessao: Mutex<Option<SessaoAudio>>,
}

#[async_trait]
impl PontaAudio for AudioDoSistema {
    async fn entrada(&self, chamada: &ChamadaRecebida, com: &str) -> Entrada {
        SemAudio.entrada(chamada, com).await
    }

    async fn abrir(&self, _com: &str, _de_mim: bool) -> Result<CanaisAudio, String> {
        let (canais, sessao) = tokio::task::spawn_blocking(zap_audio::abrir)
            .await
            .map_err(|erro| format!("áudio: {erro}"))?
            .map_err(|erro| erro.to_string())?;
        let anterior = self.trocar(Some(sessao));
        soltar(anterior);
        Ok(canais)
    }

    fn encerrada(&self, _id: &str, _situacao: SituacaoChamada) {
        soltar(self.trocar(None));
    }
}

impl AudioDoSistema {
    fn trocar(&self, nova: Option<SessaoAudio>) -> Option<SessaoAudio> {
        std::mem::replace(
            &mut self.sessao.lock().unwrap_or_else(PoisonError::into_inner),
            nova,
        )
    }
}

/// Fecha a sessão fora do executor: o fim espera a thread do áudio.
fn soltar(sessao: Option<SessaoAudio>) {
    if let Some(sessao) = sessao {
        tokio::task::spawn_blocking(move || drop(sessao));
    }
}
