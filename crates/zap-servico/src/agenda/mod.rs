//! A agenda de mensagens: a cada [`INTERVALO_AGENDA`] o [`Agendador`] envia o que venceu, pela
//! conta principal ou por uma conta de agente, e reagenda. A decisão de cada execução (envio,
//! envio perdido, nova tentativa) é a do `zap_regras::agenda`; aqui ficam o envio e a gravação
//! no histórico.
//!
//! Uma trava ordena a rodada automática, o "Enviar agora" e a edição (sem ela, a mesma mensagem
//! sairia duas vezes). Cada operação roda numa tarefa própria que leva a trava: cancelar quem
//! pediu não interrompe a gravação de um envio que já saiu.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use tokio::sync::Mutex;
use tokio::time::MissedTickBehavior;

use zap_api::Agendamento;
use zap_historico::{AgendamentoGravado, ErroHistorico};
use zap_motor_contrato::async_trait;
use zap_regras::agenda::{self, Execucao, INTERVALO_AGENDA};
use zap_regras::contas;

use crate::acoes::{Acoes, ESPERA_RECONEXAO, ErroAcao};
use crate::erro::ErroServico;
use crate::servico::Servico;
use crate::tarefa::aguardar;

/// O pedido que acompanha o erro do envio que pode ter saído.
const CONFIRA: &str = "confira a conversa antes de repetir";

/// Prazo de um envio agendado.
const PRAZO_ENVIO: Duration = Duration::from_secs(50);

/// O envio de um agendamento por uma conta: a principal são as [`Acoes`] do próprio serviço; cada
/// conta de agente, o socket do serviço dela.
#[async_trait]
pub trait EnvioAgendado: Send + Sync {
    /// Se a conta está conectada, esperando a reconexão quando a conta cuida disso. Fica fora do
    /// prazo do envio: a espera por uma conexão caída não pode virar um envio que pode ter saído.
    async fn conectada(&self) -> bool;

    /// Envia o texto ou a enquete do agendamento à conversa dele e devolve o ID da mensagem.
    ///
    /// # Errors
    ///
    /// A falha do envio; o texto dela vai para o `ultimo_erro` do agendamento.
    async fn enviar_agendado(&self, agendamento: &Agendamento) -> Result<String, ErroAcao>;
}

#[async_trait]
impl EnvioAgendado for Acoes {
    async fn conectada(&self) -> bool {
        self.garantir_conexao().await.is_ok()
    }

    async fn enviar_agendado(&self, agendamento: &Agendamento) -> Result<String, ErroAcao> {
        let mensagem = if agendamento.tipo == "enquete" {
            self.enviar_enquete(
                &agendamento.conversa,
                &agendamento.texto,
                &agendamento.opcoes,
                agendamento.multipla,
            )
            .await?
        } else {
            self.enviar_texto(&agendamento.conversa, &agendamento.texto, "", &[])
                .await?
        };
        Ok(mensagem.id)
    }
}

/// As contas de agente por onde a agenda envia, consultadas a cada uso: a conta marcada ou
/// desmarcada vale sem reiniciar o serviço da conta principal.
#[async_trait]
pub trait ContasDeAgente: Send + Sync {
    /// Os nomes das contas de agente válidas agora.
    async fn nomes(&self) -> Vec<String>;

    /// O envio pela conta de agente `nome`, se ela for de agente agora.
    async fn envio(&self, nome: &str) -> Option<Arc<dyn EnvioAgendado>>;
}

/// Contas de agente fixas, pelo nome.
#[async_trait]
impl ContasDeAgente for BTreeMap<String, Arc<dyn EnvioAgendado>> {
    async fn nomes(&self) -> Vec<String> {
        self.keys().cloned().collect()
    }

    async fn envio(&self, nome: &str) -> Option<Arc<dyn EnvioAgendado>> {
        self.get(nome).cloned()
    }
}

/// Envia as mensagens agendadas na hora certa. Clonar é barato e compartilha a trava.
#[derive(Clone)]
pub struct Agendador {
    interno: Arc<Interno>,
}

#[derive(Clone)]
struct Interno {
    servico: Servico,
    pessoal: Arc<dyn EnvioAgendado>,
    agentes: Arc<dyn ContasDeAgente>,
    fuso: TimeZone,
    vez: Arc<Mutex<()>>,
}

impl Agendador {
    /// A agenda do serviço, enviando pela conta pessoal `pessoal`, no fuso da configuração.
    pub fn novo(servico: Servico, pessoal: Arc<dyn EnvioAgendado>) -> Self {
        let fuso = servico.relogio().fuso();
        Self {
            interno: Arc::new(Interno {
                servico,
                pessoal,
                agentes: Arc::new(BTreeMap::new()),
                fuso,
                vez: Arc::default(),
            }),
        }
    }

    /// Troca o fuso do cálculo dos horários (os testes fixam um).
    #[must_use]
    pub fn com_fuso(self, fuso: TimeZone) -> Self {
        self.trocar(|interno| interno.fuso = fuso)
    }

    /// Liga as contas de agente. Os agendamentos de uma conta que não é de agente são recusados
    /// ao salvar e falham ao enviar, sem recorrer à principal.
    #[must_use]
    pub fn com_agentes(self, contas: Arc<dyn ContasDeAgente>) -> Self {
        self.trocar(|interno| interno.agentes = contas)
    }

    /// Roda a agenda a cada [`INTERVALO_AGENDA`], a primeira vez na hora, até a tarefa ser
    /// cancelada.
    pub async fn executar(&self) {
        let intervalo = Duration::try_from(INTERVALO_AGENDA).unwrap_or(Duration::from_secs(20));
        let mut relogio = tokio::time::interval(intervalo);
        relogio.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            relogio.tick().await;
            self.rodar().await;
        }
    }

    /// Envia o que venceu e reagenda.
    pub async fn rodar(&self) {
        let interno = Arc::clone(&self.interno);
        aguardar(tokio::spawn(async move {
            let _vez = Arc::clone(&interno.vez).lock_owned().await;
            interno.rodar().await;
        }))
        .await;
    }

    /// Manda o agendamento fora de hora. O envio único antecipado não sai de novo; o agendamento
    /// em nova tentativa volta ao ciclo normal.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::NaoEncontrado`] sem o agendamento; a falha do envio, também gravada no
    /// `ultimo_erro`; [`ErroAcao::Servico`] quando o histórico falha.
    pub async fn enviar_agora(&self, id: i64) -> Result<(), ErroAcao> {
        let interno = Arc::clone(&self.interno);
        aguardar(tokio::spawn(async move {
            let _vez = Arc::clone(&interno.vez).lock_owned().await;
            interno.enviar_agora(id).await
        }))
        .await
    }

    /// A agenda para a página, os ativos primeiro.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Servico`] quando o histórico falha.
    pub async fn listar(&self) -> Result<Vec<Agendamento>, ErroAcao> {
        let gravados = self
            .interno
            .servico
            .banco()
            .ler(|h| h.listar_agendamentos())
            .await?;
        Ok(gravados.into_iter().map(|g| g.agendamento).collect())
    }

    /// Valida, calcula o próximo envio e grava (cria ou atualiza, limpando o erro antigo).
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] com o motivo da validação; [`ErroAcao::Servico`] quando o
    /// histórico falha.
    pub async fn salvar(&self, agendamento: Agendamento) -> Result<Agendamento, ErroAcao> {
        let interno = Arc::clone(&self.interno);
        aguardar(tokio::spawn(async move {
            let _vez = Arc::clone(&interno.vez).lock_owned().await;
            interno.salvar(agendamento).await
        }))
        .await
    }

    /// Apaga o agendamento.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Servico`] quando o histórico falha.
    pub async fn apagar(&self, id: i64) -> Result<(), ErroAcao> {
        self.interno
            .servico
            .banco()
            .usar(move |h| h.apagar_agendamento(id))
            .await?;
        Ok(())
    }

    fn trocar(self, mudar: impl FnOnce(&mut Interno)) -> Self {
        let mut interno = Arc::unwrap_or_clone(self.interno);
        mudar(&mut interno);
        Self {
            interno: Arc::new(interno),
        }
    }
}

impl Interno {
    async fn rodar(&self) {
        let agora = self.servico.relogio().agora();
        let instante = agora.as_second();
        let vencidos = match self
            .servico
            .banco()
            .ler(move |h| h.agendamentos_vencidos(instante))
            .await
        {
            Ok(vencidos) => vencidos,
            Err(erro) => {
                log::warn!("erro ao ler a agenda: {erro}");
                return;
            }
        };
        for gravado in vencidos {
            self.executar(gravado, agora).await;
        }
    }

    async fn executar(&self, gravado: AgendamentoGravado, agora: Timestamp) {
        let AgendamentoGravado {
            agendamento,
            previsto,
        } = gravado;
        let id = agendamento.id;
        // Apagar não espera a rodada: o agendamento apagado (ou desligado) depois da leitura dos
        // vencidos não sai.
        match self
            .servico
            .banco()
            .ler(move |h| h.agendamento_por_id(id))
            .await
        {
            Ok(atual) if atual.agendamento.ativo => {}
            Ok(_) | Err(ErroServico::Historico(ErroHistorico::NaoEncontrado)) => return,
            Err(erro) => {
                log::warn!("erro ao reler o agendamento {id}: {erro}");
                return;
            }
        }
        match agenda::decidir_execucao(&agendamento, previsto, agora, &self.fuso) {
            Execucao::Perdido { proxima, erro } => {
                log::warn!("agendamento {id} {erro}");
                self.reservar(id, proxima).await;
                self.gravar(move |h| h.registrar_erro(id, &erro)).await;
            }
            Execucao::Enviar { proxima, previsto } => {
                self.reservar(id, proxima).await;
                match self.enviar_por_conta(&agendamento).await {
                    Ok(mensagem) => {
                        log::info!("agendamento {id} enviado");
                        let em = agora.as_second();
                        self.gravar(move |h| h.registrar_sucesso(id, em, &mensagem))
                            .await;
                    }
                    Err(erro) if erro.pode_ter_saido() => {
                        // Tentar de novo duplicaria a mensagem que talvez tenha saído: fica o
                        // aviso, e o agendamento segue no horário já reservado.
                        log::warn!("agendamento {id} pode ter saído: {erro}");
                        let texto = aviso_incerto(&erro);
                        self.gravar(move |h| h.registrar_erro(id, &texto)).await;
                    }
                    Err(erro) => {
                        log::warn!("agendamento {id} falhou: {erro}");
                        let (texto, proxima) =
                            (erro.to_string(), agenda::nova_tentativa(agora).as_second());
                        self.gravar(move |h| h.registrar_falha(id, &texto, proxima, previsto))
                            .await;
                    }
                }
            }
        }
    }

    async fn enviar_agora(&self, id: i64) -> Result<(), ErroAcao> {
        let gravado = match self
            .servico
            .banco()
            .ler(move |h| h.agendamento_por_id(id))
            .await
        {
            Ok(gravado) => gravado,
            Err(ErroServico::Historico(ErroHistorico::NaoEncontrado)) => {
                return Err(ErroAcao::NaoEncontrado(
                    "agendamento não encontrado".to_owned(),
                ));
            }
            Err(erro) => return Err(erro.into()),
        };
        let agendamento = gravado.agendamento;
        let mensagem = match self.enviar_por_conta(&agendamento).await {
            Ok(mensagem) => mensagem,
            Err(erro) => {
                let texto = erro.to_string();
                self.gravar(move |h| h.registrar_erro(id, &texto)).await;
                return Err(erro);
            }
        };
        let agora = self.servico.relogio().agora();
        if agendamento.repeticao == "unico" {
            self.reservar(id, None).await;
        } else if gravado.previsto > 0 {
            let proxima = agenda::proxima_execucao(&agendamento, agora, &self.fuso);
            self.reservar(id, proxima).await;
        }
        let em = agora.as_second();
        self.gravar(move |h| h.registrar_sucesso(id, em, &mensagem))
            .await;
        Ok(())
    }

    async fn salvar(&self, mut agendamento: Agendamento) -> Result<Agendamento, ErroAcao> {
        let agora = self.servico.relogio().agora();
        let agentes = self.agentes.nomes().await;
        agenda::validar_agendamento(&mut agendamento, &agentes, agora, &self.fuso)
            .map_err(|erro| ErroAcao::Invalido(erro.to_string()))?;
        let salvo = self
            .servico
            .banco()
            .usar(move |h| {
                let id = h.salvar_agendamento(&agendamento)?;
                h.agendamento_por_id(id)
            })
            .await?;
        Ok(salvo.agendamento)
    }

    /// Envia pela conta do agendamento, sem recorrer à outra quando ela falha.
    async fn enviar_por_conta(&self, agendamento: &Agendamento) -> Result<String, ErroAcao> {
        let envio = match agendamento.conta.as_str() {
            conta if contas::e_principal(conta) => Arc::clone(&self.pessoal),
            agente => self
                .agentes
                .envio(agente)
                .await
                .ok_or_else(|| ErroAcao::Invalido("conta remetente desconhecida".to_owned()))?,
        };
        if !envio.conectada().await {
            return Err(ErroAcao::SemConexao(ESPERA_RECONEXAO));
        }
        tokio::time::timeout(PRAZO_ENVIO, envio.enviar_agendado(agendamento))
            .await
            .unwrap_or(Err(ErroAcao::Prazo(PRAZO_ENVIO)))
    }

    /// Avança para o próximo horário (`None` desativa) antes de enviar: se o serviço cair no
    /// meio do envio, a mensagem não sai de novo.
    async fn reservar(&self, id: i64, proxima: Option<Timestamp>) {
        let (proxima, ativo) = proxima.map_or((0, false), |t| (t.as_second(), true));
        self.gravar(move |h| h.reservar_agendamento(id, proxima, ativo))
            .await;
    }

    /// Grava o resultado; a falha só vai ao log (a mensagem pode já ter saído).
    async fn gravar(
        &self,
        gravacao: impl FnOnce(&zap_historico::Historico) -> Result<(), ErroHistorico> + Send + 'static,
    ) {
        if let Err(erro) = self.servico.banco().usar(gravacao).await {
            log::warn!("erro ao gravar a agenda: {erro}");
        }
    }
}

/// O erro de um envio que pode ter saído, com o pedido de conferir antes de repetir.
fn aviso_incerto(erro: &ErroAcao) -> String {
    let texto = erro.to_string();
    if texto.contains(CONFIRA) {
        texto
    } else {
        format!("{texto}; {CONFIRA}")
    }
}
