//! Silenciar e arquivar as conversas fora das exceções: com a opção ligada, toda conversa que
//! não está nas permitidas fica silenciada para sempre e arquivada, aqui e no celular, e o
//! celular deixa de desarquivar ao receber mensagem.
//!
//! A conciliação roda a cada [`INTERVALO_AUTOMACAO`] e a cada evento publicado (a mensagem
//! nova de uma conversa que ainda não foi conciliada chega como evento). Cada conversa é
//! aplicada uma vez por versão da configuração; mudar a configuração ou a política aplica de
//! novo. O que o celular já aceitou fica na meta [`META_APLICADAS`], para o reinício não mandar
//! tudo outra vez, e as conversas vão em levas: alterações seguidas fazem o WhatsApp limitar a
//! conta.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use tokio::time::Instant;

use zap_api::{Automacao, Evento};
use zap_historico::{ErroHistorico, tipo_do_jid};
use zap_motor_contrato::Silencio;
use zap_regras::contas;

use crate::acoes::{Acoes, ErroAcao, parse_jid};
use crate::erro::ErroServico;
use crate::servico::Servico;

/// De quanto em quanto tempo a automação confere as conversas, além de a cada evento.
pub const INTERVALO_AUTOMACAO: Duration = Duration::from_secs(30);

/// Prazo de uma conciliação.
const PRAZO_CONCILIACAO: Duration = Duration::from_secs(45);

/// A meta com o que já foi aplicado ([`Aplicadas`] em JSON).
const META_APLICADAS: &str = "automacao_aplicadas";

/// Quantas conversas uma leva aplica, com duas alterações cada.
const CONVERSAS_POR_LEVA: usize = 5;

/// Do começo de uma leva ao começo da próxima; menor que [`INTERVALO_AUTOMACAO`], para cada
/// conciliação do relógio achar uma leva livre.
const INTERVALO_LEVA: Duration = Duration::from_secs(20);

/// Buffer da assinatura dos eventos que acordam a conciliação.
const BUFFER_EVENTOS: usize = 256;

/// A automação das conversas de uma conta. Clonar é barato e compartilha o estado.
#[derive(Clone)]
pub struct AutomacaoConversas {
    servico: Servico,
    acoes: Acoes,
    estado: Arc<Mutex<Estado>>,
}

/// O estado da automação. A trava também ordena a gravação da configuração e a conciliação.
#[derive(Default)]
struct Estado {
    /// `None` até a primeira conciliação ler a [`META_APLICADAS`].
    aplicadas: Option<Aplicadas>,
    leva: Option<Leva>,
}

/// O que já foi aplicado na versão atual da configuração: a versão, as conversas já silenciadas
/// e arquivadas e se o celular já deixou de desarquivar.
#[derive(Default, Serialize, Deserialize)]
struct Aplicadas {
    versao: String,
    conversas: BTreeSet<String>,
    manter_arquivadas: bool,
}

/// A leva em andamento.
struct Leva {
    inicio: Instant,
    feitas: usize,
}

impl Estado {
    /// Se ainda cabe uma conversa agora; a que couber já conta na leva.
    fn cabe_na_leva(&mut self) -> bool {
        let agora = Instant::now();
        let leva = match &mut self.leva {
            Some(leva) if agora.duration_since(leva.inicio) < INTERVALO_LEVA => leva,
            leva => leva.insert(Leva {
                inicio: agora,
                feitas: 0,
            }),
        };
        if leva.feitas == CONVERSAS_POR_LEVA {
            return false;
        }
        leva.feitas += 1;
        true
    }
}

impl AutomacaoConversas {
    /// A automação do serviço; as [`Acoes`] dão o intervalo da última mensagem que o arquivamento
    /// leva.
    pub fn nova(servico: Servico, acoes: Acoes) -> Self {
        Self {
            servico,
            acoes,
            estado: Arc::default(),
        }
    }

    /// A configuração gravada.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Servico`] quando o histórico falha.
    pub async fn automacao(&self) -> Result<Automacao, ErroAcao> {
        Ok(self.servico.banco().ler(|h| h.automacao()).await?)
    }

    /// Normaliza e grava a configuração, e avisa a página (evento `automacao`).
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] quando uma lista tem item inválido; [`ErroAcao::Servico`] quando
    /// o histórico falha.
    pub async fn salvar_automacao(&self, config: &Automacao) -> Result<(), ErroAcao> {
        let _estado = self.estado.lock().await;
        let config = config.clone();
        match self
            .servico
            .banco()
            .usar(move |h| h.salvar_automacao(&config))
            .await
        {
            Ok(()) => {}
            Err(ErroServico::Historico(ErroHistorico::Contas(erro))) => {
                return Err(ErroAcao::Invalido(erro.to_string()));
            }
            Err(erro) => return Err(erro.into()),
        }
        self.servico.publicar(Evento::Automacao);
        Ok(())
    }

    /// Silencia e arquiva no celular as conversas fora das exceções que ainda não foram
    /// aplicadas nesta versão da configuração, uma leva por vez, e depois da última liga "manter
    /// arquivadas" uma vez.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Servico`] quando o histórico falha; [`ErroAcao::Invalido`] com um JID gravado
    /// que não se lê; [`ErroAcao::Motor`] e [`ErroAcao::Recusado`] quando o celular não aceita a
    /// mudança (a conversa fica para a próxima conciliação).
    pub async fn conciliar(&self) -> Result<(), ErroAcao> {
        let mut estado = self.estado.lock().await;
        let config = self.servico.banco().ler(|h| h.automacao()).await?;
        let versao = serde_json::to_string(&config).unwrap_or_default();
        let mut aplicadas = match estado.aplicadas.take() {
            Some(aplicadas) => aplicadas,
            None => self.ler_aplicadas().await?,
        };
        if versao != aplicadas.versao {
            aplicadas = Aplicadas {
                versao,
                ..Aplicadas::default()
            };
            // Gravado antes de aplicar: a conciliação cortada pelo prazo relê a meta, e a antiga
            // diria que nada falta.
            self.gravar_aplicadas(&aplicadas).await?;
        }
        let resultado = self.aplicar(&config, &mut aplicadas, &mut estado).await;
        estado.aplicadas = Some(aplicadas);
        resultado
    }

    async fn aplicar(
        &self,
        config: &Automacao,
        aplicadas: &mut Aplicadas,
        estado: &mut Estado,
    ) -> Result<(), ErroAcao> {
        if !config.silenciar_arquivar {
            return Ok(());
        }
        let candidatos = self.servico.banco().ler(|h| h.candidatos()).await?;
        for candidato in candidatos {
            let jid = candidato.jid;
            let tipo = tipo_do_jid(&jid);
            if tipo == "outro" || aplicadas.conversas.contains(&jid) {
                continue;
            }
            let identidade = if !candidato.numero.is_empty() && tipo == "direta" {
                format!("{}@s.whatsapp.net", candidato.numero)
            } else {
                jid.clone()
            };
            if !contas::arquivar(config, &identidade) {
                continue;
            }
            // Só a conversa que passou nos filtros acima custa uma leitura do histórico.
            let c = jid.clone();
            let resumo = self.servico.banco().ler(move |h| h.resumo_de(&c)).await;
            if resumo.map_or(true, |r| r.ultima_tipo.is_empty()) {
                continue;
            }
            if !estado.cabe_na_leva() {
                return Ok(());
            }
            self.restringir(&jid).await?;
            aplicadas.conversas.insert(jid.clone());
            self.gravar_aplicadas(aplicadas).await?;
            self.servico.publicar_conversa(&jid);
        }
        if !aplicadas.manter_arquivadas {
            self.servico.motor().manter_arquivadas(true).await?;
            self.servico
                .banco()
                .usar(|h| h.definir_meta("desarquivar_ao_receber", "0"))
                .await?;
            aplicadas.manter_arquivadas = true;
            self.gravar_aplicadas(aplicadas).await?;
        }
        Ok(())
    }

    /// O que a execução anterior aplicou; a meta ausente ou ilegível vale como nada aplicado.
    async fn ler_aplicadas(&self) -> Result<Aplicadas, ErroAcao> {
        let texto = self.servico.banco().ler(|h| h.meta(META_APLICADAS)).await?;
        if texto.is_empty() {
            return Ok(Aplicadas::default());
        }
        Ok(serde_json::from_str(&texto).unwrap_or_else(|erro| {
            log::warn!("{META_APLICADAS} ilegível, aplicando tudo de novo: {erro}");
            Aplicadas::default()
        }))
    }

    async fn gravar_aplicadas(&self, aplicadas: &Aplicadas) -> Result<(), ErroAcao> {
        let texto = serde_json::to_string(aplicadas).unwrap_or_default();
        self.servico
            .banco()
            .usar(move |h| h.definir_meta(META_APLICADAS, &texto))
            .await?;
        Ok(())
    }

    /// Concilia na hora, a cada [`INTERVALO_AUTOMACAO`] e a cada evento publicado, enquanto
    /// conectado, até a tarefa ser cancelada; os eventos que chegam juntos valem uma passada só.
    /// O erro da última conciliação fica na meta
    /// `automacao_erro` (vazia quando deu certo). Os eventos `politica` e `automacao` fazem a
    /// próxima conciliação aplicar tudo de novo.
    pub async fn executar(&self) {
        let mut eventos = self.servico.eventos().assinar(BUFFER_EVENTOS);
        let mut proxima = Instant::now() + INTERVALO_AUTOMACAO;
        loop {
            if self.servico.motor().conectado() {
                self.conciliar_com_prazo().await;
            }
            match tokio::time::timeout_at(proxima, eventos.receber()).await {
                Err(_) => {
                    proxima += INTERVALO_AUTOMACAO;
                    // Ficou para trás (máquina suspensa): conta o intervalo a partir de agora.
                    if proxima <= Instant::now() {
                        proxima = Instant::now() + INTERVALO_AUTOMACAO;
                    }
                }
                Ok(None) => eventos = self.servico.eventos().assinar(BUFFER_EVENTOS),
                Ok(Some(evento)) => {
                    // Uma passada por despertar: os eventos que chegaram juntos (inclusive os
                    // que a própria conciliação publicou) saem do buffer sem uma passada cada.
                    let mut reaplicar = refaz_tudo(&evento);
                    while let Some(evento) = eventos.tentar_receber() {
                        reaplicar |= refaz_tudo(&evento);
                    }
                    if reaplicar {
                        self.estado.lock().await.aplicadas = Some(Aplicadas::default());
                    }
                }
            }
        }
    }

    async fn conciliar_com_prazo(&self) {
        let erro = match tokio::time::timeout(PRAZO_CONCILIACAO, self.conciliar()).await {
            Ok(Ok(())) => String::new(),
            Ok(Err(erro)) => erro.to_string(),
            Err(_) => ErroAcao::Prazo(PRAZO_CONCILIACAO).to_string(),
        };
        if !erro.is_empty() {
            log::warn!("falha na automação das conversas: {erro}");
        }
        if let Err(falha) = self
            .servico
            .banco()
            .usar(move |h| h.definir_meta("automacao_erro", &erro))
            .await
        {
            log::warn!("não foi possível gravar o erro da automação: {falha}");
        }
    }

    /// Restringe a conversa aqui e a silencia e arquiva no celular.
    async fn restringir(&self, conversa: &str) -> Result<(), ErroAcao> {
        let c = conversa.to_owned();
        self.servico
            .banco()
            .usar(move |h| h.restringir_conversa(&c))
            .await?;
        let alvo = parse_jid(conversa)?;
        let motor = self.servico.motor();
        motor.silenciar_conversa(&alvo, Silencio::Sempre).await?;
        let intervalo = self.acoes.intervalo_da_ultima(&alvo).await;
        motor
            .arquivar_conversa(&alvo, true, Some(intervalo))
            .await?;
        Ok(())
    }
}

/// Se o evento muda a configuração e a próxima passada aplica tudo de novo.
fn refaz_tudo(evento: &Evento) -> bool {
    matches!(evento, Evento::Politica | Evento::Automacao)
}
