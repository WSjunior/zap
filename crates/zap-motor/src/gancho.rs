//! Gancho de durabilidade: grava cada lote de mensagens recebidas antes do ACK.

use std::sync::Arc;

use whatsapp_rust::types::events::InboundMessage;
use whatsapp_rust::{Client, InboundDurabilityHook, async_trait};

use zap_motor_contrato::GravadorDuravel;

use crate::mensagem::converter_mensagem;

/// Liga o `InboundDurabilityHook` da whatsapp-rust ao [`GravadorDuravel`] do serviço.
///
/// A whatsapp-rust só manda o ACK do lote depois que `on_messages` devolve `Ok`; com `Err`, os
/// ACKs ficam retidos e o servidor entrega o lote de novo. O lote chega aqui na ordem do servidor e
/// segue convertido na mesma ordem. O `Event::Messages` que sai depois traz `hook_committed` e não
/// vira gravação de novo (ver `eventos`).
pub(crate) struct GanchoDurabilidade {
    gravador: Arc<dyn GravadorDuravel>,
}

impl GanchoDurabilidade {
    pub(crate) fn new(gravador: Arc<dyn GravadorDuravel>) -> Self {
        Self { gravador }
    }
}

#[async_trait]
impl InboundDurabilityHook for GanchoDurabilidade {
    async fn on_messages(
        &self,
        _client: Arc<Client>,
        batch: &[InboundMessage],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let lote: Vec<_> = batch.iter().map(converter_mensagem).collect();
        self.gravador.gravar_lote(&lote).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use whatsapp_rust::bot::Bot;
    use whatsapp_rust::{Client, InboundDurabilityHook};

    use zap_motor_contrato::{ErroGravacao, GravadorDuravel, MensagemRecebida, async_trait};

    use super::GanchoDurabilidade;
    use crate::mensagem::tests::{recebida, texto};
    use crate::sessao::abrir_sessao;

    /// Gravador de teste: guarda os lotes e devolve o resultado programado.
    struct GravadorFalso {
        falhar: bool,
        lotes: Mutex<Vec<Vec<MensagemRecebida>>>,
    }

    #[async_trait]
    impl GravadorDuravel for GravadorFalso {
        async fn gravar_lote(&self, lote: &[MensagemRecebida]) -> Result<(), ErroGravacao> {
            self.lotes
                .lock()
                .expect("trava dos lotes")
                .push(lote.to_vec());
            if self.falhar {
                Err(ErroGravacao::new("transação desfeita"))
            } else {
                Ok(())
            }
        }
    }

    /// Cliente montado sobre uma sessão nova, sem conectar (o gancho não usa o cliente).
    async fn cliente_sem_rede(pasta: &std::path::Path) -> Arc<Client> {
        let sessao = abrir_sessao(pasta, &[0x42; 32])
            .await
            .expect("abriu a sessão");
        Bot::builder()
            .with_backend(sessao)
            .build()
            .await
            .expect("montou o cliente")
            .client()
    }

    async fn rodar(falhar: bool) -> (bool, Vec<Vec<String>>) {
        let pasta = tempfile::tempdir().expect("pasta temporária");
        let cliente = cliente_sem_rede(pasta.path()).await;
        let gravador = Arc::new(GravadorFalso {
            falhar,
            lotes: Mutex::new(Vec::new()),
        });
        let gancho = GanchoDurabilidade::new(gravador.clone());
        let lote = [recebida("A1", texto("um")), recebida("A2", texto("dois"))];

        let confirmou = gancho.on_messages(cliente, &lote).await.is_ok();

        let lotes = gravador
            .lotes
            .lock()
            .expect("trava dos lotes")
            .iter()
            .map(|lote| lote.iter().map(|m| m.info.id.clone()).collect())
            .collect();
        (confirmou, lotes)
    }

    #[tokio::test]
    async fn lote_gravado_confirma_o_ack() {
        let (confirmou, lotes) = rodar(false).await;

        assert!(confirmou, "o gancho não confirmou o lote gravado");
        assert_eq!(lotes, vec![vec!["A1".to_owned(), "A2".to_owned()]]);
    }

    #[tokio::test]
    async fn falha_do_gravador_segura_o_ack() {
        let (confirmou, lotes) = rodar(true).await;

        assert!(!confirmou, "o gancho confirmou um lote que não foi gravado");
        assert_eq!(lotes, vec![vec!["A1".to_owned(), "A2".to_owned()]]);
    }
}
