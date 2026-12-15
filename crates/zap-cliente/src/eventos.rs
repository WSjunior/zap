//! Eventos em tempo real do `zap serve`: do que a escuta do `zap-sock` entrega ao que a janela
//! trata.

use zap_api::Evento;
use zap_sock::{Notificacao, Parada};

use crate::api::Sessao;

/// A escuta do serviço de uma conta numa thread própria. Soltá-la derruba a conexão: a janela
/// que troca de conta não deixa a escuta da anterior aberta.
pub(crate) struct Escuta(Parada);

impl Escuta {
    /// Escuta a `sessao` até a [`Escuta`] ser solta ou `ao_notificar` devolver `false`.
    pub(crate) fn iniciar(
        sessao: Sessao,
        mut ao_notificar: impl FnMut(Notificacao) -> bool + Send + 'static,
    ) -> Self {
        let parada = Parada::new();
        let na_thread = parada.clone();
        std::thread::spawn(move || {
            sessao.escutar(&na_thread, |notificacao| {
                if !ao_notificar(notificacao) {
                    na_thread.parar();
                }
            });
        });
        Self(parada)
    }
}

impl Drop for Escuta {
    fn drop(&mut self) {
        self.0.parar();
    }
}

/// Estado do fluxo de eventos entre uma notificação e outra.
#[derive(Debug, Default)]
pub(crate) struct Fluxo {
    caiu: bool,
}

impl Fluxo {
    /// Evento para a janela tratar, se houver. A volta depois de uma queda vira
    /// [`Evento::Recarregar`]: o que aconteceu no intervalo não chega mais pelo fluxo.
    pub(crate) fn passo(&mut self, notificacao: Notificacao) -> Option<Evento> {
        match notificacao {
            Notificacao::Evento(evento) => Some(evento),
            Notificacao::Conectado => std::mem::take(&mut self.caiu).then_some(Evento::Recarregar),
            Notificacao::Desconectado(erro) => {
                log::warn!("eventos: {erro}");
                self.caiu = true;
                None
            }
            Notificacao::EventoInvalido(erro) => {
                log::warn!("evento recusado: {erro}");
                None
            }
        }
    }
}

#[cfg(test)]
mod testes {
    use std::time::Duration;

    use zap_api::SoJid;
    use zap_sock::ErroSock;

    use super::*;

    fn queda() -> Notificacao {
        Notificacao::Desconectado(ErroSock::Prazo {
            prazo: Duration::from_secs(60),
        })
    }

    #[test]
    fn evento_do_servico_passa_direto() {
        let evento = Evento::Conversa(SoJid {
            jid: "1@g.us".into(),
        });
        assert_eq!(
            Fluxo::default().passo(Notificacao::Evento(evento.clone())),
            Some(evento)
        );
    }

    #[test]
    fn so_a_volta_depois_da_queda_recarrega() {
        let mut fluxo = Fluxo::default();
        assert_eq!(fluxo.passo(Notificacao::Conectado), None);
        assert_eq!(fluxo.passo(queda()), None);
        assert_eq!(fluxo.passo(queda()), None);
        assert_eq!(
            fluxo.passo(Notificacao::Conectado),
            Some(Evento::Recarregar)
        );
        assert_eq!(fluxo.passo(Notificacao::Conectado), None);
    }
}
