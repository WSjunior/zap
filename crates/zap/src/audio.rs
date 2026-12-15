//! O áudio das ligações da conta de pessoa: o microfone e o alto-falante padrão do sistema.

use std::sync::{Mutex, MutexGuard, PoisonError};

use zap_api::EstadoChamada;
use zap_audio::SessaoAudio;
use zap_historico::SituacaoChamada;
use zap_motor_contrato::{CanaisAudio, ChamadaRecebida, MotivoFim, async_trait};
use zap_servico::{Entrada, PontaAudio, SemAudio};

/// A ponta de áudio da conta de pessoa: toca as chamadas de voz 1:1 como a [`SemAudio`] e, ao
/// atender ou ligar, abre o microfone e o alto-falante do sistema.
#[derive(Debug, Default)]
pub(crate) struct AudioDoSistema {
    /// O áudio da chamada em andamento; uma por conta.
    aberta: Mutex<Option<Aberta>>,
}

/// O áudio aberto e a chamada dele, que só se sabe quando ela começa.
#[derive(Debug)]
struct Aberta {
    id: Option<String>,
    _sessao: SessaoAudio,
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
        let anterior = self.travar().replace(Aberta {
            id: None,
            _sessao: sessao,
        });
        soltar(anterior);
        Ok(canais)
    }

    fn iniciada(&self, estado: &EstadoChamada) -> bool {
        if let Some(aberta) = self.travar().as_mut().filter(|a| a.id.is_none()) {
            aberta.id = Some(estado.id.clone());
        }
        true
    }

    fn encerrada(&self, id: &str, _situacao: SituacaoChamada, _motivo: MotivoFim) {
        // Só o áudio desta chamada: o de uma chamada nova, aberto enquanto esta gravava o
        // registro, continua.
        let mut aberta = self.travar();
        if aberta.as_ref().is_some_and(|a| a.id.as_deref() == Some(id)) {
            soltar(aberta.take());
        }
    }
}

impl AudioDoSistema {
    fn travar(&self) -> MutexGuard<'_, Option<Aberta>> {
        self.aberta.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Fecha o áudio fora do executor: o fim espera a thread do áudio.
fn soltar(aberta: Option<Aberta>) {
    if let Some(aberta) = aberta {
        tokio::task::spawn_blocking(move || drop(aberta));
    }
}
