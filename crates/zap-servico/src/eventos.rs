//! Publicador dos eventos do serviço para a página e o tray.
//!
//! Cada assinante tem um buffer próprio. Publicar nunca bloqueia: o assinante com o buffer cheio
//! é desligado (o canal fecha) e reconecta por conta própria, para que uma aba travada não segure
//! a gravação dos eventos do motor. O transporte SSE (`GET /eventos`) é da 5.4.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::mpsc;

use zap_api::Evento;

/// Buffer de cada assinante do SSE.
pub const BUFFER_ASSINANTE: usize = 256;

/// Entrega cada evento publicado a todos os assinantes. Clonar compartilha os mesmos assinantes.
#[derive(Clone, Default)]
pub struct Publicador {
    assinantes: Arc<Mutex<Assinantes>>,
}

/// Uma assinatura do [`Publicador`]. Soltar a assinatura cancela.
pub struct Assinatura {
    id: u64,
    receptor: mpsc::Receiver<Arc<Evento>>,
    publicador: Publicador,
}

#[derive(Default)]
struct Assinantes {
    proximo: u64,
    canais: HashMap<u64, mpsc::Sender<Arc<Evento>>>,
}

impl Publicador {
    /// Publica o evento para todos os assinantes, sem esperar nenhum deles.
    pub fn publicar(&self, evento: Evento) {
        let evento = Arc::new(evento);
        let mut assinantes = self.travar();
        let mut desligar = Vec::new();
        for (id, canal) in &assinantes.canais {
            if canal.try_send(Arc::clone(&evento)).is_err() {
                desligar.push(*id);
            }
        }
        for id in desligar {
            assinantes.canais.remove(&id);
        }
    }

    /// Assina os eventos com um buffer de `buffer` eventos (no mínimo 1). Quem não esvaziar o
    /// buffer a tempo é desligado: a assinatura recebe o que já estava nele e depois fecha.
    pub fn assinar(&self, buffer: usize) -> Assinatura {
        let (canal, receptor) = mpsc::channel(buffer.max(1));
        let mut assinantes = self.travar();
        let id = assinantes.proximo;
        assinantes.proximo += 1;
        assinantes.canais.insert(id, canal);
        Assinatura {
            id,
            receptor,
            publicador: self.clone(),
        }
    }

    /// Desliga todos os assinantes: cada um recebe o que já estava no buffer e depois fecha.
    pub fn encerrar(&self) {
        self.travar().canais.clear();
    }

    fn travar(&self) -> std::sync::MutexGuard<'_, Assinantes> {
        // A trava só guarda o mapa de canais: um pânico no meio não deixa estado pela metade.
        self.assinantes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl Assinatura {
    /// O próximo evento; `None` depois de cancelada ou desligada, quando o buffer acabar.
    pub async fn receber(&mut self) -> Option<Arc<Evento>> {
        self.receptor.recv().await
    }

    /// O próximo evento já no buffer, sem esperar; `None` com o buffer vazio ou fechado.
    pub fn tentar_receber(&mut self) -> Option<Arc<Evento>> {
        self.receptor.try_recv().ok()
    }

    /// Cancela a assinatura; pode ser chamada mais de uma vez.
    pub fn cancelar(&self) {
        self.publicador.travar().canais.remove(&self.id);
    }
}

impl Drop for Assinatura {
    fn drop(&mut self) {
        self.cancelar();
    }
}

#[cfg(test)]
mod tests {
    use zap_api::SoJid;

    use super::*;

    fn conversa(jid: &str) -> Evento {
        Evento::Conversa(SoJid {
            jid: jid.to_owned(),
        })
    }

    #[test]
    fn entrega_a_todos() {
        let publicador = Publicador::default();
        let mut a = publicador.assinar(10);
        let mut b = publicador.assinar(10);

        publicador.publicar(conversa("1"));

        assert_eq!(a.tentar_receber().as_deref(), Some(&conversa("1")));
        assert_eq!(b.tentar_receber().as_deref(), Some(&conversa("1")));
    }

    #[test]
    fn cancelar_fecha_e_idempotente() {
        let publicador = Publicador::default();
        let mut assinatura = publicador.assinar(1);

        assinatura.cancelar();
        assinatura.cancelar();

        assert_eq!(
            assinatura.tentar_receber(),
            None,
            "canal deveria estar fechado"
        );
        assert!(
            assinatura.receptor.is_closed(),
            "canal deveria estar fechado"
        );
        publicador.publicar(conversa("x"));
    }

    #[test]
    fn assinante_lento_e_descartado_sem_bloquear() {
        let publicador = Publicador::default();
        let mut lento = publicador.assinar(2);
        let mut rapido = publicador.assinar(2000);

        for i in 0..1000 {
            publicador.publicar(conversa(&i.to_string()));
        }

        let mut recebidos = 0;
        while lento.tentar_receber().is_some() {
            recebidos += 1;
        }
        assert_eq!(
            recebidos, 2,
            "o lento deveria receber o que coube no buffer e ser fechado"
        );
        assert!(lento.receptor.is_closed(), "o lento deveria ser fechado");
        assert_eq!(
            rapido.tentar_receber().as_deref(),
            Some(&conversa("0")),
            "o rápido continua recebendo em ordem"
        );
    }

    #[test]
    fn publicar_sem_assinantes() {
        Publicador::default().publicar(conversa("x"));
    }
}
