//! O foco da janela: com a janela em foco a conta fica "online", como no WhatsApp Web, e o tray
//! recebe o evento `foco` para não notificar a conversa que está na tela.

use std::time::Duration;

use tokio::sync::watch;

use zap_api::Evento;

use crate::acoes::Acoes;
use crate::eventos::Publicador;

/// Prazo de cada pedido de presença ao motor.
const PRAZO_PRESENCA: Duration = Duration::from_secs(10);

/// O foco pedido pela janela. Uma tarefa só manda a presença, sempre com o último valor pedido,
/// para que uma troca rápida de foco não deixe a conta "online" por pedidos fora de ordem. A
/// tarefa termina quando o último clone sai.
#[derive(Clone)]
pub(super) struct Foco {
    pedido: watch::Sender<bool>,
    eventos: Publicador,
}

impl Foco {
    /// Sobe a tarefa da presença. A conta começa indisponível.
    pub(super) fn novo(acoes: Acoes, eventos: Publicador) -> Self {
        let (pedido, mut recebido) = watch::channel(false);
        tokio::spawn(async move {
            let mut enviado = false;
            while recebido.changed().await.is_ok() {
                let focada = *recebido.borrow_and_update();
                if focada == enviado {
                    continue;
                }
                match tokio::time::timeout(PRAZO_PRESENCA, acoes.definir_presenca(focada)).await {
                    Ok(Ok(())) => enviado = focada,
                    Ok(Err(erro)) => log::warn!("erro ao definir presença: {erro}"),
                    Err(_) => {
                        log::warn!("erro ao definir presença: sem resposta em {PRAZO_PRESENCA:?}")
                    }
                }
            }
        });
        Self { pedido, eventos }
    }

    /// A janela mostra `conversa` (vazia: nenhuma) e está ou não em foco: pede a presença e avisa
    /// o tray.
    pub(super) fn definir(&self, conversa: &str, focada: bool) {
        self.pedido.send_replace(focada);
        self.eventos.publicar(Evento::Foco(zap_api::Foco {
            conversa: conversa.to_owned(),
            focada,
        }));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use tokio::sync::oneshot;

    use zap_historico::Chave;
    use zap_motor_falso::MotorFalso;

    use super::Foco;
    use crate::{Acoes, Gravador, Publicador, RelogioSistema, SemExtensao, Servico};

    /// Teto da espera pela presença: só estoura se a tarefa do foco travar.
    const TETO: Duration = Duration::from_secs(10);

    /// Os pedidos que chegam com uma presença em andamento (a rede lenta) se acumulam, e depois
    /// dela só o último sai, na ordem.
    #[tokio::test(start_paused = true)]
    async fn foco_aplica_o_ultimo_valor_em_ordem() {
        let pasta = tempfile::tempdir().expect("pasta temporária");
        let motor = Arc::new(MotorFalso::default());
        let servico = Servico::abrir(
            motor.clone(),
            &pasta.path().join("historico.db"),
            &Chave::de_bytes([0x5a; 32]),
            Publicador::default(),
            Arc::new(RelogioSistema::default()),
        )
        .expect("serviço");
        let gravador = Gravador::novo(servico.clone(), Arc::new(SemExtensao));
        let foco = Foco::novo(
            Acoes::novo(servico.clone(), gravador),
            servico.eventos().clone(),
        );
        // Com a primeira presença em andamento, a janela troca o foco 20 vezes e sai da conversa.
        let janela = foco.clone();
        motor.ao_chamar("definir_presenca", move || {
            for i in 0..20 {
                janela.definir("g@g.us", i % 2 == 0);
            }
            janela.definir("", false);
        });
        let (avisar, segunda) = oneshot::channel();
        motor.ao_chamar("definir_presenca", move || {
            let _ = avisar.send(());
        });

        foco.definir("g@g.us", true);
        tokio::time::timeout(TETO, segunda)
            .await
            .expect("a segunda presença saiu")
            .expect("o gancho da segunda presença rodou");

        let enviadas: Vec<String> = motor
            .chamadas()
            .into_iter()
            .filter(|chamada| chamada.metodo == "definir_presenca")
            .map(|chamada| chamada.detalhe)
            .collect();
        assert_eq!(enviadas, ["Disponivel", "Indisponivel"]);
    }
}
