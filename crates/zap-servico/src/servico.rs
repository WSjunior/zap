//! O serviço de uma conta: motor, histórico, publicador de eventos e relógio.

use std::path::Path;
use std::sync::Arc;

use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};

use zap_api::{Evento, SoJid};
use zap_historico::{Chave, Historico};
use zap_motor_contrato::Motor;
use zap_regras::agente::Politica;

use crate::agente::FontePolitica;
use crate::banco::Banco;
use crate::erro::ErroServico;
use crate::eventos::Publicador;

/// O relógio do serviço, injetado para os testes não dependerem da hora real.
pub trait Relogio: Send + Sync {
    /// O instante atual.
    fn agora(&self) -> Timestamp;

    /// O fuso dos horários que o serviço calcula e mostra.
    fn fuso(&self) -> TimeZone;
}

/// O relógio do sistema, no fuso da configuração.
#[derive(Debug, Clone)]
pub struct RelogioSistema {
    fuso: TimeZone,
}

impl RelogioSistema {
    /// O relógio no `fuso`.
    pub fn novo(fuso: TimeZone) -> Self {
        Self { fuso }
    }
}

impl Default for RelogioSistema {
    /// O relógio no fuso do sistema.
    fn default() -> Self {
        Self::novo(TimeZone::system())
    }
}

/// O que todas as áreas do serviço compartilham. Clonar é barato e compartilha o mesmo estado.
#[derive(Clone)]
pub struct Servico {
    motor: Arc<dyn Motor>,
    banco: Banco,
    eventos: Publicador,
    relogio: Arc<dyn Relogio>,
    /// A política da conta de agente; `None` nas outras contas.
    agente: Option<Arc<FontePolitica>>,
}

impl Relogio for RelogioSistema {
    fn agora(&self) -> Timestamp {
        Timestamp::now()
    }

    fn fuso(&self) -> TimeZone {
        self.fuso.clone()
    }
}

impl Servico {
    /// Abre o histórico da conta em duas conexões, a de escrita e a só de leitura, e monta o
    /// serviço sobre elas (ver [`Servico::novo`]). O histórico já precisa estar cifrado: a
    /// conversão do banco em claro vem antes.
    ///
    /// # Errors
    ///
    /// [`ErroServico::Historico`] com os erros de [`Historico::abrir`] e de
    /// [`Historico::abrir_leitura`].
    pub fn abrir(
        motor: Arc<dyn Motor>,
        caminho: &Path,
        chave: &Chave,
        eventos: Publicador,
        relogio: Arc<dyn Relogio>,
    ) -> Result<Self, ErroServico> {
        let escrita = Arc::new(Historico::abrir(caminho, chave)?);
        let leitura = Arc::new(Historico::abrir_leitura(caminho, chave)?);
        Ok(Self::novo(motor, escrita, leitura, eventos, relogio))
    }

    /// Monta o serviço sobre o motor e as duas conexões do mesmo histórico já abertas.
    ///
    /// As gravações vão pela `escrita`; as leituras para a página (e para a API) vão pela
    /// `leitura`, aberta com [`Historico::abrir_leitura`]. Cada conexão tem a própria trava e o
    /// banco está em WAL: um lote grande do histórico não segura a leitura. A conexão de leitura
    /// vê o último commit, o que basta porque toda gravação termina antes da leitura que depende
    /// dela (a publicação de uma mensagem vem depois do commit dela, e a resposta de uma ação da
    /// API, depois da gravação da ação).
    pub fn novo(
        motor: Arc<dyn Motor>,
        escrita: Arc<Historico>,
        leitura: Arc<Historico>,
        eventos: Publicador,
        relogio: Arc<dyn Relogio>,
    ) -> Self {
        Self {
            motor,
            banco: Banco::novo(escrita, leitura),
            eventos,
            relogio,
            agente: None,
        }
    }

    /// O serviço de uma conta de agente, com a política lida da `fonte`.
    #[must_use]
    pub fn com_agente(mut self, fonte: FontePolitica) -> Self {
        self.agente = Some(Arc::new(fonte));
        self
    }

    /// O publicador dos eventos para a página e o tray.
    pub fn eventos(&self) -> &Publicador {
        &self.eventos
    }

    pub(crate) fn motor(&self) -> &dyn Motor {
        self.motor.as_ref()
    }

    /// A política atual da conta de agente; `None` nas outras contas e quando o `conta.toml`
    /// não vale (ninguém é reconhecido).
    pub(crate) async fn politica(&self) -> Option<Politica> {
        match &self.agente {
            Some(fonte) => fonte.atual().await,
            None => None,
        }
    }

    pub(crate) fn banco(&self) -> &Banco {
        &self.banco
    }

    pub(crate) fn relogio(&self) -> &dyn Relogio {
        self.relogio.as_ref()
    }

    /// O instante atual no fuso da configuração.
    pub(crate) fn agora_local(&self) -> ZonedDateTime {
        let relogio = self.relogio();
        relogio.agora().to_zoned_datetime(relogio.fuso())
    }

    /// O instante em RFC 3339 no fuso da configuração.
    pub(crate) fn horario(&self, segundos: i64) -> String {
        horario_em(segundos, self.relogio().fuso())
    }

    pub(crate) fn publicar(&self, evento: Evento) {
        self.eventos.publicar(evento);
    }

    /// Avisa a página e o tray de que a conversa mudou.
    pub(crate) fn publicar_conversa(&self, conversa: &str) {
        self.publicar(Evento::Conversa(SoJid {
            jid: conversa.to_owned(),
        }));
    }

    /// Manda a mensagem como está no histórico (com citação, reações e votos) e avisa que a
    /// conversa mudou.
    pub(crate) async fn publicar_mensagem(&self, conversa: &str, id: &str) {
        let (c, i) = (conversa.to_owned(), id.to_owned());
        match self.banco().ler(move |h| h.mensagem_por_id(&c, &i)).await {
            Ok(mensagem) => {
                self.publicar(Evento::Mensagem(Box::new(mensagem)));
                self.publicar_conversa(conversa);
            }
            Err(erro) => log::warn!("erro ao ler a mensagem {id} para publicar: {erro}"),
        }
    }
}

/// O instante em RFC 3339, com o deslocamento do `fuso`.
fn horario_em(segundos: i64, fuso: TimeZone) -> String {
    Timestamp::from_second(segundos)
        .map(|t| {
            t.to_zoned_datetime(fuso)
                .strftime("%Y-%m-%dT%H:%M:%S%:z")
                .to_string()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn horario_sai_com_o_deslocamento_do_fuso() {
        let em = |nome: &str| horario_em(100, TimeZone::get(nome).expect("fuso"));
        assert_eq!(em("America/Sao_Paulo"), "1969-12-31T21:01:40-03:00");
        assert_eq!(em("UTC"), "1970-01-01T00:01:40+00:00");
    }
}
