//! Gravação dos eventos do motor no histórico.
//!
//! O [`Gravador`] recebe o motor pelos dois caminhos do contrato: as mensagens decifradas pelo
//! [`GravadorDuravel`], antes do ACK, e os demais eventos pelo [`ReceptorEventos`], que só
//! enfileira; [`Gravador::rodar`] esvazia a fila, um evento por vez, na ordem de chegada.
//!
//! O que a gravação dispara fora do histórico e da página (resposta automática, interações,
//! aprovações e menções da ponte de agente) entra pela [`ExtensaoGravacao`], que a 5.2 e a 5.5
//! implementam.
//!
//! Os votos que vêm no lote de histórico vão para a conversa unificada (a do telefone, quando a
//! conversa veio pelo `@lid`), onde a enquete foi gravada. Gravados na conversa do evento, esses
//! votos se perderiam nas conversas `@lid`.

mod captura;
mod conteudo;
mod estado;
mod grupos;
mod historico_sync;
mod lid;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use thiserror::Error;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use wacore_binary::Jid;
use waproto::whatsapp as wa;

use zap_api::Evento;
use zap_historico::Mensagem;
use zap_motor_contrato::{
    ErroGravacao, ErroMotor, EventoMotor, GravadorDuravel, MensagemRecebida, ReceptorEventos,
    async_trait,
};

use crate::chamadas::Chamadas;
use crate::erro::ErroServico;
use crate::servico::Servico;

pub(crate) use conteudo::{precisa_bruto, serializar};
pub(crate) use grupos::{e_da_conta, grupo_para_banco, participante_e_meu};

/// Meta com o motivo de votos não confiáveis (entra no `sincronizado` do `GET /status`).
const META_VOTOS_ERRO: &str = "lembrete_votos_erro";

/// Grava no histórico o que o motor entrega e publica o que mudou. Clonar compartilha o mesmo
/// estado (fila, mapa de `@lid`, adiados).
#[derive(Clone)]
pub struct Gravador {
    nucleo: Arc<Nucleo>,
}

/// Por que a sessão não pode continuar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum Encerramento {
    /// Aparelho desvinculado no celular ([`EventoMotor::SessaoEncerrada`]).
    #[error("aparelho desvinculado no celular; rode `zap pair` para vincular de novo")]
    Desvinculado,
    /// Outra conexão assumiu a sessão ([`EventoMotor::SessaoSubstituida`]).
    #[error("outra conexão com a mesma sessão assumiu; confira se há outro zap serve rodando")]
    SessaoSubstituida,
    /// Logout pedido pela API (`POST /api/desconectar`).
    #[error("conta desconectada pela API; conecte de novo pela janela do zap")]
    Desconectada,
}

/// O que falta para o histórico estar em dia.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Pendencia {
    /// A fila offline desta conexão ainda não acabou: votos recentes podem faltar.
    #[error("sincronização offline ainda não concluída nesta conexão")]
    OfflineIncompleto,
    /// O motor não está conectado.
    #[error("conta desconectada")]
    Desconectada,
    /// Um voto não pôde ser decifrado ou gravado (meta `lembrete_votos_erro`).
    #[error("votos não confiáveis: {0}")]
    VotosNaoConfiaveis(String),
    /// O histórico não respondeu.
    #[error(transparent)]
    Historico(#[from] ErroServico),
}

/// Falha da ressincronização versionada do app state ([`Gravador::ressincronizar`]).
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ErroRessincronizacao {
    /// O pedido não chegou ao servidor.
    #[error("ressincronização do app state recusada pelo motor: {0}")]
    Motor(#[from] ErroMotor),
    /// Alguma coleção ficou sem sincronizar; a marca não é gravada e a próxima subida tenta de
    /// novo.
    #[error("ressincronização do app state incompleta")]
    Incompleta,
    /// O pedido passou do prazo.
    #[error("ressincronização do app state sem resposta em {0:?}")]
    Prazo(Duration),
    /// O histórico não respondeu.
    #[error(transparent)]
    Historico(#[from] ErroServico),
}

/// Ponto de extensão da gravação, para o que a 5.2 (interações, automação) e a 5.5 (aprovações e
/// menções da ponte de agente) fazem a cada mensagem. Os métodos têm o comportamento neutro por padrão.
#[async_trait]
pub trait ExtensaoGravacao: Send + Sync {
    /// Chamado para cada mensagem recebida, antes de qualquer gravação, ao vivo e no histórico
    /// (a escolha de uma aprovação e a troca da lista de aprovação citada).
    async fn antes_de_gravar(
        &self,
        _recebida: &MensagemRecebida,
        _do_historico: bool,
    ) -> AntesDeGravar {
        AntesDeGravar::Gravar
    }

    /// Chamado depois do commit, para cada mensagem que a gravação inseriu de fato (nunca numa
    /// reentrega), na ordem do lote e antes da publicação dela na página. Recebe também as do
    /// histórico, com [`MensagemInserida::do_historico`] ligado (a interação vale para os dois; as
    /// regras de mensagem nova, só para as ao vivo).
    ///
    /// Roda dentro da gravação do lote, com a trava de sessão do remetente presa no motor: nada
    /// aqui pode esperar um envio (ver [`GravadorDuravel`]).
    async fn mensagem_inserida(&self, _inserida: &MensagemInserida) {}
}

/// Decisão da [`ExtensaoGravacao`] sobre uma mensagem antes da gravação.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum AntesDeGravar {
    /// Grava a mensagem como veio.
    Gravar,
    /// Grava com este conteúdo no lugar do recebido.
    Trocar(Arc<wa::Message>),
    /// A extensão tratou a mensagem: nada é gravado.
    Consumida,
}

/// Uma mensagem que acabou de entrar no histórico.
#[derive(Debug, Clone, PartialEq)]
pub struct MensagemInserida {
    /// A linha gravada, com a conversa já unificada no telefone.
    pub gravada: Mensagem,
    /// A mensagem como o motor entregou (depois da troca da extensão, quando houve).
    pub recebida: MensagemRecebida,
    /// Veio de um lote de histórico: sem publicação e sem as regras de mensagem nova.
    pub do_historico: bool,
}

/// Os lotes de histórico gravados desde que o gravador existe e quando chegou o último (no
/// relógio do tokio, que os testes pausam).
#[derive(Default)]
struct Lotes {
    total: u64,
    ultimo: Option<Instant>,
}

/// A extensão que não faz nada.
#[derive(Debug, Clone, Copy, Default)]
pub struct SemExtensao;

struct Nucleo {
    servico: Servico,
    extensao: Arc<dyn ExtensaoGravacao>,
    /// `@lid` -> telefone, vindo dos lotes de histórico.
    lids: Mutex<HashMap<String, String>>,
    offline_completo: AtomicBool,
    /// O logout pedido pela API está em andamento: o `SessaoEncerrada` que ele publica é dele, não
    /// do celular.
    saindo: AtomicBool,
    fim: watch::Sender<Option<Encerramento>>,
    lotes: watch::Sender<Lotes>,
    adiados: Mutex<estado::Adiados>,
    /// Uma ressincronização versionada por vez.
    ressincronizando: tokio::sync::Mutex<()>,
    bloqueados: Mutex<Vec<Jid>>,
    tarefas: Mutex<Vec<JoinHandle<()>>>,
    fila: mpsc::UnboundedSender<EventoMotor>,
    consumidor: tokio::sync::Mutex<mpsc::UnboundedReceiver<EventoMotor>>,
    /// Para onde vão os eventos de chamada; sem elas, são descartados.
    chamadas: OnceLock<Chamadas>,
}

impl Lotes {
    /// Conta um lote que acabou de ser gravado.
    fn chegou(&mut self) {
        self.total += 1;
        self.ultimo = Some(Instant::now());
    }
}

#[async_trait]
impl ExtensaoGravacao for SemExtensao {}

impl Gravador {
    /// Monta o gravador do serviço com a extensão da gravação ([`SemExtensao`] quando não há).
    pub fn novo(servico: Servico, extensao: Arc<dyn ExtensaoGravacao>) -> Self {
        let (fila, consumidor) = mpsc::unbounded_channel();
        Self {
            nucleo: Arc::new(Nucleo {
                servico,
                extensao,
                lids: Mutex::default(),
                offline_completo: AtomicBool::new(false),
                saindo: AtomicBool::new(false),
                fim: watch::Sender::new(None),
                lotes: watch::Sender::new(Lotes::default()),
                adiados: Mutex::default(),
                ressincronizando: tokio::sync::Mutex::new(()),
                bloqueados: Mutex::default(),
                tarefas: Mutex::default(),
                fila,
                consumidor: tokio::sync::Mutex::new(consumidor),
                chamadas: OnceLock::new(),
            }),
        }
    }

    /// Passa os eventos de chamada às `chamadas` da conta. Só a primeira ligação vale.
    pub fn ligar_chamadas(&self, chamadas: Chamadas) {
        if self.nucleo.chamadas.set(chamadas).is_err() {
            log::warn!("as chamadas do gravador já estavam ligadas");
        }
    }

    /// Esvazia a fila do [`ReceptorEventos`], um evento por vez, até o runtime encerrar. Roda
    /// numa tarefa só.
    pub async fn rodar(&self) {
        let mut consumidor = self.nucleo.consumidor.lock().await;
        while let Some(evento) = consumidor.recv().await {
            self.tratar(evento).await;
        }
    }

    /// Trata um evento do motor. Falhas do histórico vão para o log: o evento não volta.
    pub async fn tratar(&self, evento: EventoMotor) {
        self.atualizar_offline(&evento);
        match evento {
            EventoMotor::Mensagens(lote) => {
                if let Err(erro) = self.gravar_mensagens(&lote, false).await {
                    log::error!("erro ao gravar {} mensagens: {erro}", lote.len());
                }
            }
            EventoMotor::Recibo(recibo) => self.tratar_recibo(recibo).await,
            EventoMotor::PresencaConversa(presenca) => {
                self.tratar_presenca_conversa(presenca).await;
            }
            EventoMotor::PresencaContato(presenca) => self.tratar_presenca(presenca).await,
            EventoMotor::Historico(lote) => self.gravar_historico(*lote).await,
            EventoMotor::Grupo(mudanca) => self.tratar_grupo(mudanca).await,
            EventoMotor::Conectado => self.conectado(),
            EventoMotor::ListaDeBloqueio(jids) => {
                log::info!("lista de bloqueio lida: {} contatos", jids.len());
                *travar(&self.nucleo.bloqueados) = jids;
            }
            EventoMotor::SessaoEncerrada { .. } if self.nucleo.saindo.load(Ordering::Acquire) => {
                self.encerrar(Encerramento::Desconectada);
            }
            EventoMotor::SessaoEncerrada { motivo } => {
                log::warn!("aparelho desvinculado no celular (motivo {motivo})");
                self.encerrar(Encerramento::Desvinculado);
            }
            EventoMotor::SessaoSubstituida => {
                log::warn!("outra conexão assumiu a sessão");
                self.encerrar(Encerramento::SessaoSubstituida);
            }
            EventoMotor::Desconectado => {
                log::info!("desconectado do WhatsApp; o motor tenta reconectar");
            }
            EventoMotor::FalhaConexao { codigo, mensagem } => log::warn!(
                "falha ao conectar: motivo {codigo} {}",
                mensagem.unwrap_or_default()
            ),
            EventoMotor::BanimentoTemporario { codigo, duracao } => {
                log::warn!("conta com bloqueio temporário: código {codigo} por {duracao:?}");
            }
            EventoMotor::ClienteDesatualizado => log::error!(
                "versão do motor recusada pelo WhatsApp; atualize a dependência e recompile"
            ),
            EventoMotor::ChamadaRecebida(_) | EventoMotor::ChamadaEncerrada { .. } => {
                if let Some(chamadas) = self.nucleo.chamadas.get() {
                    chamadas.receber(evento).await;
                }
            }
            EventoMotor::SincronizacaoAppStateFalhou {
                relatorio,
                conectado,
            } => log::warn!(
                "sincronização do app state incompleta (conectado: {conectado}): {relatorio:?}"
            ),
            outro => self.tratar_estado(outro).await,
        }
    }

    /// Espera as tarefas que o gravador soltou (busca de grupos, canais e contatos ao conectar,
    /// pedidos de ressincronização), inclusive as que elas soltarem. Para encerrar em ordem e
    /// para os testes.
    pub async fn concluir_pendentes(&self) {
        loop {
            let tarefas = std::mem::take(&mut *travar(&self.nucleo.tarefas));
            if tarefas.is_empty() {
                return;
            }
            for tarefa in tarefas {
                if let Err(erro) = tarefa.await
                    && erro.is_panic()
                {
                    std::panic::resume_unwind(erro.into_panic());
                }
            }
        }
    }

    /// Espera o motivo do encerramento da sessão; o primeiro vence.
    pub async fn fim(&self) -> Encerramento {
        let mut receptor = self.nucleo.fim.subscribe();
        loop {
            if let Some(motivo) = *receptor.borrow_and_update() {
                return motivo;
            }
            // O emissor vive no próprio gravador: o canal não fecha enquanto `self` existe.
            if receptor.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    }

    /// Se o que chegou com a conta fora já está gravado: fila offline desta conexão concluída,
    /// motor conectado e nenhum voto perdido.
    ///
    /// # Errors
    ///
    /// A primeira [`Pendencia`] que impede, nesta ordem: fila offline, conexão e votos.
    pub async fn sincronizado(&self) -> Result<(), Pendencia> {
        if !self.nucleo.offline_completo.load(Ordering::SeqCst) {
            return Err(Pendencia::OfflineIncompleto);
        }
        if !self.servico().motor().conectado() {
            return Err(Pendencia::Desconectada);
        }
        let erro_votos = self
            .servico()
            .banco()
            .ler(|h| h.meta(META_VOTOS_ERRO))
            .await?;
        if erro_votos.is_empty() {
            Ok(())
        } else {
            Err(Pendencia::VotosNaoConfiaveis(erro_votos))
        }
    }

    /// Espera o primeiro lote de histórico e depois `silencio` sem lote novo, contado desde o
    /// último lote (que pode ter chegado antes da chamada), ou no máximo `maximo` ao todo.
    /// Devolve quantos lotes chegaram desde que o gravador existe.
    pub async fn aguardar_historico(&self, silencio: Duration, maximo: Duration) -> u64 {
        let mut lotes = self.nucleo.lotes.subscribe();
        let espera = async {
            loop {
                let ultimo = lotes.borrow_and_update().ultimo;
                let mudou = match ultimo {
                    // Sem lote ainda: espera o primeiro.
                    None => lotes.changed().await,
                    // Um lote novo antes do fim do silêncio recomeça a contagem.
                    Some(ultimo) => {
                        match tokio::time::timeout_at(ultimo + silencio, lotes.changed()).await {
                            Ok(mudou) => mudou,
                            Err(_) => return,
                        }
                    }
                };
                // O emissor vive no próprio gravador: o canal só fecha com ele destruído.
                if mudou.is_err() {
                    return;
                }
            }
        };
        if tokio::time::timeout(maximo, espera).await.is_err() {
            log::info!("histórico: prazo de {maximo:?} esgotado esperando os lotes");
        }
        self.nucleo.lotes.borrow().total
    }

    /// A lista de bloqueio lida na última conexão.
    pub fn bloqueados(&self) -> Vec<Jid> {
        travar(&self.nucleo.bloqueados).clone()
    }

    /// Acompanha o bloqueio ou desbloqueio que esta conta acabou de fazer: a lista em memória só
    /// se renova sozinha a cada conexão.
    pub(crate) fn atualizar_bloqueio(&self, jid: &Jid, bloquear: bool) {
        let mut bloqueados = travar(&self.nucleo.bloqueados);
        bloqueados.retain(|b| b != jid);
        if bloquear {
            bloqueados.push(jid.clone());
        }
    }

    fn servico(&self) -> &Servico {
        &self.nucleo.servico
    }

    fn publicar(&self, evento: Evento) {
        self.servico().publicar(evento);
    }

    /// Liga o sinal no fim da fila offline e desliga na queda e no começo de outra fila.
    ///
    /// O `Conectado` não desliga: a whatsapp-rust o publica depois do fim da fila quando ela está
    /// vazia, e o sinal não voltaria nessa conexão.
    fn atualizar_offline(&self, evento: &EventoMotor) {
        match evento {
            EventoMotor::SincronizacaoOfflineConcluida { .. } => {
                self.nucleo.offline_completo.store(true, Ordering::SeqCst);
            }
            EventoMotor::Desconectado
            | EventoMotor::PreviaSincronizacaoOffline { .. }
            | EventoMotor::SincronizacaoOfflineInterrompida { .. }
            | EventoMotor::SessaoEncerrada { .. }
            | EventoMotor::SessaoSubstituida => {
                self.nucleo.offline_completo.store(false, Ordering::SeqCst);
            }
            _ => {}
        }
    }

    /// Marca o logout pedido pela API como em andamento; `false` quando outro já estava.
    pub(crate) fn comecar_saida(&self) -> bool {
        self.nucleo
            .saindo
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    /// Solta a marca do logout que não chegou a ser pedido.
    pub(crate) fn soltar_saida(&self) {
        self.nucleo.saindo.store(false, Ordering::Release);
    }

    pub(crate) fn encerrar(&self, motivo: Encerramento) {
        self.nucleo.fim.send_if_modified(|atual| {
            if atual.is_some() {
                return false;
            }
            *atual = Some(motivo);
            true
        });
    }

    /// Solta uma tarefa do gravador e a guarda para [`Gravador::concluir_pendentes`].
    fn soltar(&self, tarefa: impl Future<Output = ()> + Send + 'static) {
        let alca = tokio::spawn(tarefa);
        let mut tarefas = travar(&self.nucleo.tarefas);
        tarefas.retain(|t| !t.is_finished());
        tarefas.push(alca);
    }
}

#[async_trait]
impl GravadorDuravel for Gravador {
    async fn gravar_lote(&self, lote: &[MensagemRecebida]) -> Result<(), ErroGravacao> {
        self.gravar_mensagens(lote, false)
            .await
            .map_err(ErroGravacao::new)
    }
}

impl ReceptorEventos for Gravador {
    fn receber(&self, evento: EventoMotor) {
        // O consumidor vive no próprio gravador: o envio só falha com ele já destruído.
        if self.nucleo.fila.send(evento).is_err() {
            log::error!("fila de eventos do gravador fechada; evento descartado");
        }
    }
}

/// Trava um estado em memória (do gravador, das chamadas). Um pânico no meio deixa só um mapa,
/// uma lista ou a chamada da vez, sem invariante a proteger.
pub(crate) fn travar<T>(trava: &Mutex<T>) -> MutexGuard<'_, T> {
    trava.lock().unwrap_or_else(PoisonError::into_inner)
}
