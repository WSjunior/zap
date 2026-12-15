//! A ligação tardia entre o motor e o gravador: o motor nasce com a [`Ponte`] no lugar do
//! gravador e do receptor de eventos, porque o [`Gravador`] precisa do serviço, que precisa do
//! motor. Até [`Ponte::ligar`], os eventos esperam na ordem em que chegaram e os lotes de
//! mensagens esperam o gravador; depois, tudo segue direto para ele.
//!
//! A ponte também observa o resultado do pareamento, que o `zap pair` espera.

use std::sync::{Mutex, PoisonError};

use tokio::sync::{mpsc, watch};

use zap_motor_contrato::{
    ErroGravacao, EventoMotor, GravadorDuravel, MensagemRecebida, ReceptorEventos, async_trait,
};
use zap_servico::Gravador;

/// O resultado do pareamento por código.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Pareamento {
    /// O celular aceitou o código.
    Concluido,
    /// O WhatsApp recusou o pareamento, com o motivo.
    Falhou(String),
}

/// O gravador e o receptor do motor, ligados ao [`Gravador`] depois que ele existe.
pub(crate) struct Ponte {
    /// Os eventos que chegaram antes do gravador; `None` depois de ligado.
    pendentes: Mutex<Option<Vec<EventoMotor>>>,
    gravador: watch::Sender<Option<Gravador>>,
    pareamento: watch::Sender<Option<Pareamento>>,
    /// Quem acompanha o pareamento passo a passo (a conexão pela interface).
    avisos: Option<mpsc::UnboundedSender<EventoMotor>>,
}

impl Ponte {
    /// A ponte ainda sem o gravador.
    pub(crate) fn nova() -> Self {
        Self {
            pendentes: Mutex::new(Some(Vec::new())),
            gravador: watch::Sender::new(None),
            pareamento: watch::Sender::new(None),
            avisos: None,
        }
    }

    /// Como a [`Ponte::nova`], com um canal que recebe cada evento do pareamento.
    pub(crate) fn com_avisos() -> (Self, mpsc::UnboundedReceiver<EventoMotor>) {
        let (avisos, receptor) = mpsc::unbounded_channel();
        let ponte = Self {
            avisos: Some(avisos),
            ..Self::nova()
        };
        (ponte, receptor)
    }

    /// Liga o gravador: entrega a ele os eventos que esperavam, na ordem, e solta os lotes de
    /// mensagens parados em [`GravadorDuravel::gravar_lote`].
    pub(crate) fn ligar(&self, gravador: Gravador) {
        let mut pendentes = self
            .pendentes
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for evento in pendentes.take().unwrap_or_default() {
            gravador.receber(evento);
        }
        self.gravador.send_replace(Some(gravador));
    }

    /// Espera o resultado do pareamento (o primeiro que chegar vale).
    pub(crate) async fn pareamento(&self) -> Pareamento {
        let mut receptor = self.pareamento.subscribe();
        if let Ok(resultado) = receptor.wait_for(Option::is_some).await
            && let Some(resultado) = resultado.clone()
        {
            return resultado;
        }
        // O emissor vive na própria ponte: o canal não fecha enquanto `self` existe.
        std::future::pending().await
    }

    /// Guarda o resultado do pareamento, se o evento for dele.
    fn observar(&self, evento: &EventoMotor) {
        let resultado = match evento {
            EventoMotor::PareamentoConcluido { .. } => Pareamento::Concluido,
            EventoMotor::PareamentoFalhou { motivo } => Pareamento::Falhou(motivo.clone()),
            _ => return,
        };
        self.pareamento.send_if_modified(|atual| {
            if atual.is_some() {
                return false;
            }
            *atual = Some(resultado);
            true
        });
    }
}

/// Se o evento é do pareamento da conta.
fn eh_do_pareamento(evento: &EventoMotor) -> bool {
    matches!(
        evento,
        EventoMotor::QrPareamento { .. }
            | EventoMotor::QrPareamentoEsgotado
            | EventoMotor::CodigoPareamentoVencido
            | EventoMotor::PareamentoConcluido { .. }
            | EventoMotor::PareamentoFalhou { .. }
    )
}

#[async_trait]
impl GravadorDuravel for Ponte {
    async fn gravar_lote(&self, lote: &[MensagemRecebida]) -> Result<(), ErroGravacao> {
        let mut receptor = self.gravador.subscribe();
        let gravador = receptor
            .wait_for(Option::is_some)
            .await
            .ok()
            .and_then(|ligado| ligado.clone());
        match gravador {
            Some(gravador) => gravador.gravar_lote(lote).await,
            // O emissor vive na própria ponte: sem ele, não há quem grave.
            None => Err(ErroGravacao::new(std::io::Error::other(
                "gravador encerrado antes de ligar",
            ))),
        }
    }
}

impl ReceptorEventos for Ponte {
    fn receber(&self, evento: EventoMotor) {
        self.observar(&evento);
        if eh_do_pareamento(&evento)
            && let Some(avisos) = &self.avisos
        {
            // Depois de conectada, a conta não tem mais quem acompanhe.
            let _ = avisos.send(evento.clone());
        }
        // Só interessam a quem acompanha: não ocupam a fila do gravador.
        if matches!(
            evento,
            EventoMotor::QrPareamento { .. }
                | EventoMotor::QrPareamentoEsgotado
                | EventoMotor::CodigoPareamentoVencido
        ) {
            return;
        }
        let mut pendentes = self
            .pendentes
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(fila) = pendentes.as_mut() {
            fila.push(evento);
        } else if let Some(gravador) = self.gravador.borrow().as_ref() {
            gravador.receber(evento);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use zap_historico::Chave;
    use zap_motor_contrato::Motor;
    use zap_servico::{Encerramento, Publicador, RelogioSistema, SemExtensao, Servico};

    use super::*;
    use zap_motor_falso::{LID_PROPRIO, MotorFalso, TELEFONE_PROPRIO};

    /// Teto das esperas: só estoura se a ponte travar.
    const TETO: Duration = Duration::from_secs(5);

    fn gravador(pasta: &std::path::Path) -> Gravador {
        let banco = pasta.join("historico.db");
        let chave = Chave::carregar_ou_criar(&pasta.join("chave"), &banco).expect("chave");
        let motor: Arc<dyn Motor> = Arc::new(MotorFalso::default());
        let servico = Servico::abrir(
            motor,
            &banco,
            &chave,
            Publicador::default(),
            Arc::new(RelogioSistema::default()),
        )
        .expect("serviço");
        Gravador::novo(servico, Arc::new(SemExtensao))
    }

    #[tokio::test]
    async fn eventos_antes_do_gravador_chegam_a_ele_na_ordem() {
        let pasta = tempfile::tempdir().expect("pasta");
        let ponte = Ponte::nova();
        ponte.receber(EventoMotor::SessaoSubstituida);
        ponte.receber(EventoMotor::SessaoEncerrada {
            motivo: "401".to_owned(),
        });
        let gravador = gravador(pasta.path());
        ponte.ligar(gravador.clone());
        let fila = tokio::spawn({
            let gravador = gravador.clone();
            async move { gravador.rodar().await }
        });
        let motivo = tokio::time::timeout(TETO, gravador.fim())
            .await
            .expect("fim");
        assert_eq!(
            motivo,
            Encerramento::SessaoSubstituida,
            "o primeiro evento vale primeiro"
        );
        fila.abort();
    }

    #[tokio::test]
    async fn lote_de_mensagens_espera_o_gravador() {
        let pasta = tempfile::tempdir().expect("pasta");
        let ponte = Arc::new(Ponte::nova());
        let lote = tokio::spawn({
            let ponte = ponte.clone();
            async move { ponte.gravar_lote(&[]).await }
        });
        tokio::task::yield_now().await;
        assert!(!lote.is_finished(), "sem gravador, o lote espera");
        ponte.ligar(gravador(pasta.path()));
        tokio::time::timeout(TETO, lote)
            .await
            .expect("o lote sai com o gravador")
            .expect("tarefa")
            .expect("lote gravado");
    }

    #[tokio::test]
    async fn o_primeiro_resultado_do_pareamento_vale() {
        let ponte = Ponte::nova();
        ponte.receber(EventoMotor::PareamentoFalhou {
            motivo: "401".to_owned(),
        });
        ponte.receber(EventoMotor::PareamentoConcluido {
            jid: TELEFONE_PROPRIO.parse().expect("JID"),
            lid: LID_PROPRIO.parse().expect("LID"),
        });
        let resultado = tokio::time::timeout(TETO, ponte.pareamento())
            .await
            .expect("resultado");
        assert_eq!(resultado, Pareamento::Falhou("401".to_owned()));
    }
}
