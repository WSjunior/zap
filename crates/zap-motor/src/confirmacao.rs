//! A confirmação do servidor a cada envio. A whatsapp-rust devolve `Ok` assim que escreve a
//! mensagem (`src/client/node_io.rs:2932`: "a nacked send still resolves Ok"), e a recusa só chega
//! depois, no `<ack>` com `error`, que ela publica como [`Event::ServerAck`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::oneshot;
use whatsapp_rust::types::events::{Event, EventHandler, EventInterest, EventKind};

use zap_motor_contrato::ErroMotor;

/// Os envios que esperam o `<ack>` do servidor, pelo ID da mensagem.
#[derive(Default)]
pub(crate) struct Confirmacoes {
    pendentes: Mutex<HashMap<String, oneshot::Sender<Option<String>>>>,
}

/// A espera de um envio; sai da lista quando termina ou é abandonada.
pub(crate) struct Espera {
    confirmacoes: Arc<Confirmacoes>,
    id: String,
    resposta: oneshot::Receiver<Option<String>>,
}

impl Confirmacoes {
    /// Registra a espera antes do envio: o `<ack>` pode chegar antes de o envio devolver.
    pub(crate) fn esperar(self: &Arc<Self>, id: String) -> Espera {
        let (aviso, resposta) = oneshot::channel();
        self.lista().insert(id.clone(), aviso);
        Espera {
            confirmacoes: Arc::clone(self),
            id,
            resposta,
        }
    }

    fn lista(&self) -> std::sync::MutexGuard<'_, HashMap<String, oneshot::Sender<Option<String>>>> {
        self.pendentes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl EventHandler for Confirmacoes {
    fn handle_event(&self, evento: Arc<Event>) {
        let Event::ServerAck(ack) = &*evento else {
            return;
        };
        // O recibo que esta conta manda leva o ID da mensagem recebida: o ack dele não conta. Sem
        // classe, vale como o da mensagem.
        if ack
            .class
            .as_deref()
            .is_some_and(|classe| classe != "message")
        {
            return;
        }
        if let Some(aviso) = self.lista().remove(&ack.id) {
            let _ = aviso.send(ack.error.clone());
        }
    }

    fn interest(&self) -> EventInterest {
        EventInterest::of(&[EventKind::ServerAck])
    }
}

impl Espera {
    /// O resultado do envio pelo `<ack>`: o nack vira [`ErroMotor::EnvioRecusado`]. Sem `<ack>` dentro
    /// do `prazo` (a conexão caiu depois de escrever), a mensagem pode ter saído e o envio segue como
    /// feito, com aviso no log: como erro, ela ficaria fora do histórico.
    pub(crate) async fn resultado(mut self, prazo: Duration) -> Result<(), ErroMotor> {
        match tokio::time::timeout(prazo, &mut self.resposta).await {
            Ok(Ok(Some(codigo))) => Err(ErroMotor::EnvioRecusado(codigo)),
            Ok(Ok(None)) => Ok(()),
            Ok(Err(_)) | Err(_) => {
                log::warn!(
                    "envio {} sem confirmação do WhatsApp em {prazo:?}; a mensagem pode não ter saído",
                    self.id
                );
                Ok(())
            }
        }
    }
}

impl Drop for Espera {
    fn drop(&mut self) {
        self.confirmacoes.lista().remove(&self.id);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use whatsapp_rust::types::events::{Event, EventHandler, ServerAck};

    use zap_motor_contrato::ErroMotor;

    use super::Confirmacoes;

    const PRAZO: Duration = Duration::from_secs(30);

    fn ack(id: &str, classe: Option<&str>, erro: Option<&str>) -> Arc<Event> {
        Arc::new(Event::ServerAck(
            ServerAck::builder()
                .id(id.to_owned())
                .maybe_class(classe.map(str::to_owned))
                .maybe_error(erro.map(str::to_owned))
                .build(),
        ))
    }

    #[tokio::test]
    async fn nack_do_envio_vira_recusa_com_o_codigo() {
        for classe in [Some("message"), None] {
            let confirmacoes = Arc::new(Confirmacoes::default());
            let espera = confirmacoes.esperar("3EB0A".to_owned());

            confirmacoes.handle_event(ack("3EB0A", classe, Some("463")));

            assert_eq!(
                espera.resultado(PRAZO).await,
                Err(ErroMotor::EnvioRecusado("463".to_owned())),
                "classe {classe:?}"
            );
        }
    }

    #[tokio::test]
    async fn ack_sem_erro_confirma_o_envio() {
        let confirmacoes = Arc::new(Confirmacoes::default());
        let espera = confirmacoes.esperar("3EB0B".to_owned());

        confirmacoes.handle_event(ack("3EB0B", Some("message"), None));

        assert_eq!(espera.resultado(PRAZO).await, Ok(()));
    }

    /// Sem `<ack>` no prazo (a conexão caiu depois de escrever) a mensagem pode ter saído: o envio
    /// segue como feito, para ela entrar no histórico.
    #[tokio::test(start_paused = true)]
    async fn ack_de_recibo_com_o_mesmo_id_nao_decide_o_envio() {
        let confirmacoes = Arc::new(Confirmacoes::default());
        let espera = confirmacoes.esperar("3EB0C".to_owned());

        confirmacoes.handle_event(ack("3EB0C", Some("receipt"), Some("479")));

        assert_eq!(espera.resultado(PRAZO).await, Ok(()));
    }
}
