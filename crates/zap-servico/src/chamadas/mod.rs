//! Ligações de voz e de vídeo da conta: o estado da chamada, os prazos e o registro no histórico.
//!
//! Cada conta tem uma chamada por vez ([`Chamadas`]). Quem cuida do áudio é a [`PontaAudio`]: a
//! placa de som na conta pessoal e a ponte com o agente na conta de agente. Ela também decide o
//! que fazer com a chamada que começa a tocar.
//!
//! Regras:
//! - a chamada recebida toca por até [`PRAZO_TOQUE`] e então vira perdida (o celular pode
//!   continuar tocando: o fim que o WhatsApp mandar depois não muda o registro);
//! - outra chamada que chega durante uma chamada é recusada e fica perdida;
//! - a chamada feita espera [`PRAZO_ATENDER`] desde a oferta; sem conexão do áudio até lá, é
//!   desligada e fica sem resposta;
//! - só o primeiro fim de cada chamada vale; a duração conta desde a conexão do áudio, pelo
//!   relógio do tokio;
//! - os prazos correm no `tokio::time`, que os testes pausam;
//! - atender, recusar e ligar rodam numa tarefa própria: quem pediu pode desistir (a conexão do
//!   cliente cai) sem deixar o estado pela metade.
//!
//! Cada mudança sai no evento `chamada` ([`EstadoChamada`]), e a chamada que acaba vira uma linha
//! da conversa ([`zap_historico::RegistroChamada`]), publicada como `mensagem`.
//!
//! O vídeo (só nas contas de pessoa) passa pela [`video::PonteVideo`] da chamada, que a janela
//! alcança pelo WebSocket `/chamadas/video`.

mod rotas;
mod video;

use std::collections::HashSet;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use thiserror::Error;
use tokio::sync::{Notify, oneshot};
use tokio::time::Instant;
use wacore_binary::{Jid, Server};

use zap_api::{EstadoChamada, Evento, ItemTranscricao};
use zap_historico::{RegistroChamada, SituacaoChamada};
use zap_motor_contrato::{
    AlcaChamada, CanaisAudio, ChamadaRecebida, ErroMotor, EventoChamada, EventoMotor, MotivoFim,
    async_trait,
};

use crate::ErroServico;
use crate::gravador::travar;
use crate::servico::Servico;
use crate::servidor::Servidor;

pub(crate) use rotas::{ROTAS_CHAMADAS, ROTAS_DE_PESSOA};

use video::PonteVideo;

/// Quanto uma chamada recebida toca aqui antes de virar perdida.
pub const PRAZO_TOQUE: Duration = Duration::from_secs(45);

/// Quanto uma chamada feita espera o outro lado atender, desde a oferta.
pub const PRAZO_ATENDER: Duration = Duration::from_secs(30);

/// O que fazer com a chamada que começou a tocar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entrada {
    /// Toca e espera quem usa a conta atender ou recusar.
    Tocar,
    /// Atende na hora (a ponta já tem o áudio).
    Atender,
    /// Recusa; a chamada fica perdida.
    Recusar,
    /// Deixa tocar só no celular, sem registro aqui.
    Ignorar,
}

/// Quem cuida do áudio das chamadas da conta.
#[async_trait]
pub trait PontaAudio: Send + Sync {
    /// O que fazer com a chamada que começou a tocar; `com` é a conversa de quem liga (o
    /// telefone, quando o `@lid` se resolveu).
    async fn entrada(&self, chamada: &ChamadaRecebida, com: &str) -> Entrada;

    /// O áudio de uma chamada que vai começar, atendida ou feita para `com`.
    ///
    /// # Errors
    ///
    /// O motivo de não haver áudio (sem dispositivo, sem agente); a chamada não começa.
    async fn abrir(&self, com: &str, de_mim: bool) -> Result<CanaisAudio, String>;

    /// A chamada começou: foi atendida, ou a oferta saiu. Com `false`, a ponta já não tem como
    /// levar a chamada (o agente caiu enquanto ela começava), e a conta desliga.
    fn iniciada(&self, _estado: &EstadoChamada) -> bool {
        true
    }

    /// O áudio conectou: os dois lados já se ouvem.
    fn conectada(&self, _estado: &EstadoChamada) {}

    /// A chamada acabou, já registrada na conversa. O `motivo` é o do motor quando a chamada
    /// passou pela alça; nas outras, o que corresponde à `situacao`.
    fn encerrada(&self, _id: &str, _situacao: SituacaoChamada, _motivo: MotivoFim) {}
}

/// A ponta de uma conta sem áudio: deixa tocar as chamadas de voz 1:1 e não atende nenhuma.
#[derive(Debug, Clone, Copy, Default)]
pub struct SemAudio;

#[async_trait]
impl PontaAudio for SemAudio {
    async fn entrada(&self, chamada: &ChamadaRecebida, _com: &str) -> Entrada {
        if chamada.video || chamada.grupo {
            Entrada::Ignorar
        } else {
            Entrada::Tocar
        }
    }

    async fn abrir(&self, _com: &str, _de_mim: bool) -> Result<CanaisAudio, String> {
        Err("sem áudio nesta conta".to_owned())
    }
}

/// Como acabou uma chamada feita por esta conta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultadoLigacao {
    Atendida,
    NaoAtendida,
    Recusada,
}

/// Uma chamada feita: o ID e o resultado, que chega no atendimento ou, sem ele, quando ela acaba.
#[derive(Debug)]
pub struct Ligacao {
    pub id: String,
    pub resultado: oneshot::Receiver<ResultadoLigacao>,
}

/// Por que um pedido sobre a chamada não foi feito.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ErroChamada {
    /// Nenhuma chamada tocando com esse ID.
    #[error("a chamada {0} não está tocando")]
    NaoTocando(String),
    /// Nenhuma chamada em andamento.
    #[error("nenhuma chamada em andamento")]
    SemChamada,
    /// Já há uma chamada nesta conta.
    #[error("já há uma chamada em andamento")]
    Ocupado,
    /// Pedido inválido (destino que não é conversa direta).
    #[error("{0}")]
    Invalido(String),
    /// A ponta não tem áudio para a chamada.
    #[error("sem áudio para a chamada: {0}")]
    SemAudio(String),
    /// O motor recusou o pedido.
    #[error(transparent)]
    Motor(#[from] ErroMotor),
    /// O serviço está encerrando e o pedido não terminou.
    #[error("o serviço está encerrando")]
    Encerrando,
}

/// As chamadas de uma conta. Clonar compartilha o mesmo estado.
#[derive(Clone)]
pub struct Chamadas {
    nucleo: Arc<Nucleo>,
}

struct Nucleo {
    servico: Servico,
    ponta: Arc<dyn PontaAudio>,
    ativa: Mutex<Option<Ativa>>,
    /// As chamadas já tiradas da conta cujo registro ainda está sendo gravado: o fim que o motor
    /// mandar nesse meio-tempo não grava outra situação. Trava sempre depois de `ativa`.
    encerrando: Mutex<HashSet<String>>,
    /// As chamadas que a ponta mandou ignorar, para o fim delas também não virar registro.
    ignoradas: Mutex<HashSet<String>>,
    /// Avisa cada chamada concluída, para o fim do serviço esperar o registro.
    concluida: Notify,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fase {
    Tocando,
    Chamando,
    EmChamada,
}

/// A chamada da conta. Com `id` vazio, é a reserva de uma chamada feita cuja oferta ainda não
/// saiu.
struct Ativa {
    id: String,
    com: String,
    de_mim: bool,
    /// Quando começou, em segundos Unix.
    em: i64,
    fase: Fase,
    /// Um atender ou recusar está em curso; quem o fez conclui a chamada.
    pedido: bool,
    /// O fim que chegou (prazo do toque, aviso do motor) durante o pedido.
    fim: Option<SituacaoChamada>,
    alca: Option<Arc<dyn AlcaChamada>>,
    /// Quando o áudio conectou: no relógio do tokio (a duração) e em segundos Unix.
    conectada: Option<(Instant, i64)>,
    mudo: bool,
    resultado: Option<oneshot::Sender<ResultadoLigacao>>,
    /// Chamada de vídeo (oferta com vídeo, ligada com vídeo ou passada a vídeo).
    video: bool,
    camera: bool,
    camera_do_outro: bool,
    pedido_de_video: bool,
    /// O vídeo entre o motor e a janela, desde que a chamada é de vídeo.
    ponte: Option<Arc<PonteVideo>>,
}

impl Ativa {
    fn nova(id: String, com: String, de_mim: bool, em: i64, fase: Fase) -> Self {
        Self {
            id,
            com,
            de_mim,
            em,
            fase,
            pedido: false,
            fim: None,
            alca: None,
            conectada: None,
            mudo: false,
            resultado: None,
            video: false,
            camera: false,
            camera_do_outro: false,
            pedido_de_video: false,
            ponte: None,
        }
    }

    /// A ponte do vídeo, criada na primeira vez que a chamada precisa dela.
    fn ponte(&mut self) -> Arc<PonteVideo> {
        Arc::clone(self.ponte.get_or_insert_with(PonteVideo::nova))
    }

    /// Tocando aqui, com ou sem pedido em curso.
    fn toca(&self, id: &str) -> bool {
        self.id == id && self.fase == Fase::Tocando && self.alca.is_none()
    }

    /// Tocando aqui, sem pedido em curso: pode ser atendida, recusada ou perdida.
    fn tocando_livre(&self, id: &str) -> bool {
        self.toca(id) && !self.pedido
    }

    /// O estado da chamada na fase em que ela está.
    fn estado(&self) -> EstadoChamada {
        self.estado_como(self.fase.nome())
    }

    fn estado_como(&self, estado: &str) -> EstadoChamada {
        EstadoChamada {
            estado: estado.to_owned(),
            id: self.id.clone(),
            com: self.com.clone(),
            de_mim: self.de_mim,
            conectada_em: self.conectada.map_or(0, |(_, em)| em),
            mudo: self.mudo,
            video: self.video,
            camera: self.camera,
            camera_do_outro: self.camera_do_outro,
            pedido_de_video: self.pedido_de_video,
        }
    }
}

impl Fase {
    fn nome(self) -> &'static str {
        match self {
            Self::Tocando => "tocando",
            Self::Chamando => "chamando",
            Self::EmChamada => "em_chamada",
        }
    }
}

impl Chamadas {
    /// As chamadas da conta do `servico`, com o áudio da `ponta`.
    pub fn nova(servico: Servico, ponta: Arc<dyn PontaAudio>) -> Self {
        Self {
            nucleo: Arc::new(Nucleo {
                servico,
                ponta,
                ativa: Mutex::new(None),
                encerrando: Mutex::default(),
                ignoradas: Mutex::default(),
                concluida: Notify::new(),
            }),
        }
    }

    /// A chamada em andamento, quando há.
    pub fn estado(&self) -> Option<EstadoChamada> {
        self.travar()
            .as_ref()
            .filter(|a| !a.id.is_empty())
            .map(Ativa::estado)
    }

    /// Trata um evento de chamada do motor; os outros eventos não fazem nada.
    pub async fn receber(&self, evento: EventoMotor) {
        match evento {
            EventoMotor::ChamadaRecebida(chamada) => self.chegou(chamada).await,
            EventoMotor::ChamadaEncerrada { id, de, em, motivo } => {
                self.parou_de_tocar(&id, &de, em, motivo).await
            }
            _ => {}
        }
    }

    /// Atende a chamada `id`, que está tocando; numa de vídeo, com a câmera desligada.
    ///
    /// # Errors
    ///
    /// Os de [`Chamadas::atender_com`].
    pub async fn atender(&self, id: &str) -> Result<(), ErroChamada> {
        self.atender_com(id, false).await
    }

    /// Atende a chamada `id`, que está tocando. Numa chamada de vídeo, o vídeo do outro lado chega
    /// sempre, e `camera` diz se a desta conta já começa ligada.
    ///
    /// # Errors
    ///
    /// [`ErroChamada::NaoTocando`], [`ErroChamada::SemAudio`] (e a chamada é recusada) e
    /// [`ErroChamada::Motor`] (e ela continua tocando).
    pub async fn atender_com(&self, id: &str, camera: bool) -> Result<(), ErroChamada> {
        let (chamadas, id) = (self.clone(), id.to_owned());
        separado(async move { chamadas.atender_agora(&id, camera).await }).await
    }

    async fn atender_agora(&self, id: &str, camera: bool) -> Result<(), ErroChamada> {
        let (com, ponte) = self.pedir(id)?;
        let canais = match self.nucleo.ponta.abrir(&com, false).await {
            Ok(canais) => canais,
            Err(motivo) => {
                log::warn!("chamada {id} recusada: {motivo}");
                if let Err(erro) = self.nucleo.servico.motor().recusar(id).await {
                    log::warn!("erro ao recusar a chamada {id}: {erro}");
                }
                if let Some(ativa) = self.tirar(|a| a.toca(id)) {
                    self.concluir(ativa, SituacaoChamada::Recusada, 0).await;
                }
                return Err(ErroChamada::SemAudio(motivo));
            }
        };
        let video = ponte.as_ref().map(|p| p.canais());
        let alca: Arc<dyn AlcaChamada> =
            match self.nucleo.servico.motor().atender(id, canais, video).await {
                Ok(alca) => Arc::from(alca),
                Err(erro) => {
                    self.soltar(id).await;
                    return Err(ErroChamada::Motor(erro));
                }
            };
        let camera = camera && ponte.is_some();
        if let Some(ponte) = ponte.as_ref().filter(|_| !camera) {
            // O vídeo do outro lado chega mesmo assim: só a câmera desta conta fica desligada.
            ponte.soltar_camera();
            if let Err(erro) = alca.desligar_camera().await {
                log::warn!("erro ao desligar a câmera ao atender a chamada {id}: {erro}");
            }
        }
        let estado = {
            let mut ativa = self.travar();
            match ativa.as_mut() {
                Some(a) if a.id == id => {
                    a.pedido = false;
                    a.fim = None;
                    a.alca = Some(Arc::clone(&alca));
                    a.fase = Fase::EmChamada;
                    a.camera = camera;
                    Some(a.estado())
                }
                _ => None,
            }
        };
        let Some(estado) = estado else {
            // Acabou de tocar enquanto o atender corria.
            alca.desligar().await;
            return Err(ErroChamada::NaoTocando(id.to_owned()));
        };
        self.comecar(estado, alca).await;
        Ok(())
    }

    /// Recusa a chamada `id`, que está tocando.
    ///
    /// # Errors
    ///
    /// [`ErroChamada::NaoTocando`] e [`ErroChamada::Motor`] (e ela continua tocando).
    pub async fn recusar(&self, id: &str) -> Result<(), ErroChamada> {
        let (chamadas, id) = (self.clone(), id.to_owned());
        separado(async move { chamadas.recusar_agora(&id).await }).await
    }

    async fn recusar_agora(&self, id: &str) -> Result<(), ErroChamada> {
        self.pedir(id)?;
        if let Err(erro) = self.nucleo.servico.motor().recusar(id).await {
            self.soltar(id).await;
            return Err(ErroChamada::Motor(erro));
        }
        if let Some(ativa) = self.tirar(|a| a.toca(id)) {
            self.concluir(ativa, SituacaoChamada::Recusada, 0).await;
        }
        Ok(())
    }

    /// Marca o pedido sobre a chamada `id`, que toca sem outro pedido; devolve a conversa e, na
    /// chamada de vídeo, a ponte do vídeo.
    fn pedir(&self, id: &str) -> Result<(String, Option<Arc<PonteVideo>>), ErroChamada> {
        let mut ativa = self.travar();
        match ativa.as_mut() {
            Some(a) if a.tocando_livre(id) => {
                a.pedido = true;
                Ok((a.com.clone(), a.ponte.clone()))
            }
            _ => Err(ErroChamada::NaoTocando(id.to_owned())),
        }
    }

    /// O pedido sobre a chamada `id` falhou: ela volta a tocar, ou acaba com o fim que chegou
    /// durante o pedido.
    async fn soltar(&self, id: &str) {
        let tirada = {
            let mut ativa = self.travar();
            let fim = ativa.as_mut().filter(|a| a.toca(id)).and_then(|a| {
                a.pedido = false;
                a.fim
            });
            fim.and_then(|situacao| Some((self.retirar(&mut ativa)?, situacao)))
        };
        if let Some((ativa, situacao)) = tirada {
            self.concluir(ativa, situacao, 0).await;
        }
    }

    /// Desliga a chamada em andamento; a que está tocando é recusada.
    ///
    /// # Errors
    ///
    /// [`ErroChamada::SemChamada`] e os de [`Chamadas::recusar`].
    pub async fn desligar(&self) -> Result<(), ErroChamada> {
        let alvo = self
            .travar()
            .as_ref()
            .filter(|a| !a.id.is_empty())
            .map(|a| (a.id.clone(), a.alca.clone()));
        let (id, alca) = alvo.ok_or(ErroChamada::SemChamada)?;
        match alca {
            Some(alca) => {
                alca.desligar().await;
                Ok(())
            }
            None => self.recusar(&id).await,
        }
    }

    /// Fim do serviço: desliga a chamada em andamento (a que toca é recusada) e espera o registro
    /// dela.
    pub async fn encerrar(&self) {
        match self.desligar().await {
            Ok(()) | Err(ErroChamada::SemChamada) => {}
            Err(erro) => log::warn!("erro ao desligar a chamada no fim do serviço: {erro}"),
        }
        loop {
            // Criado antes de olhar: a conclusão que vier depois da olhada acorda a espera.
            let concluida = self.nucleo.concluida.notified();
            if self.travar().is_none() && travar(&self.nucleo.encerrando).is_empty() {
                return;
            }
            concluida.await;
        }
    }

    /// A transcrição da chamada `id`, na ordem das falas.
    ///
    /// # Errors
    ///
    /// [`ErroServico::Historico`] com [`ErroHistorico::NaoEncontrado`] quando a chamada não está
    /// no histórico, e os do banco.
    pub async fn transcricao(&self, id: &str) -> Result<Vec<ItemTranscricao>, ErroServico> {
        let id = id.to_owned();
        self.nucleo
            .servico
            .banco()
            .ler(move |h| h.transcricao(&id))
            .await
    }

    /// Liga ou desliga o mudo da chamada em andamento.
    ///
    /// # Errors
    ///
    /// [`ErroChamada::SemChamada`] e [`ErroChamada::Motor`].
    pub async fn mudo(&self, mudo: bool) -> Result<(), ErroChamada> {
        let alca = self
            .travar()
            .as_ref()
            .and_then(|a| a.alca.clone())
            .ok_or(ErroChamada::SemChamada)?;
        alca.mudo(mudo).await?;
        let estado = {
            let mut ativa = self.travar();
            ativa.as_mut().filter(|a| a.id == alca.id()).map(|a| {
                a.mudo = mudo;
                a.estado()
            })
        };
        if let Some(estado) = estado {
            self.publicar(estado);
        }
        Ok(())
    }

    /// Liga ou desliga a câmera desta conta na chamada em andamento. Numa chamada de voz, ligar
    /// pede ao outro lado para passar a vídeo; com o pedido dele esperando, aceita.
    ///
    /// # Errors
    ///
    /// [`ErroChamada::SemChamada`] e [`ErroChamada::Motor`].
    pub async fn camera(&self, ligada: bool) -> Result<(), ErroChamada> {
        let (alca, ponte) = {
            let mut ativa = self.travar();
            let a = ativa
                .as_mut()
                .filter(|a| a.alca.is_some())
                .ok_or(ErroChamada::SemChamada)?;
            (a.alca.clone().ok_or(ErroChamada::SemChamada)?, a.ponte())
        };
        if ligada {
            alca.ligar_camera(ponte.canais()).await?;
        } else {
            ponte.soltar_camera();
            alca.desligar_camera().await?;
        }
        let estado = {
            let mut ativa = self.travar();
            ativa.as_mut().filter(|a| a.id == alca.id()).map(|a| {
                a.camera = ligada;
                if ligada {
                    a.video = true;
                    a.pedido_de_video = false;
                }
                a.estado()
            })
        };
        if let Some(estado) = estado {
            self.publicar(estado);
        }
        Ok(())
    }

    /// O vídeo da chamada em andamento, quando ela é de vídeo.
    pub(crate) fn ponte_video(&self) -> Option<Arc<PonteVideo>> {
        self.travar().as_ref().and_then(|a| a.ponte.clone())
    }

    /// O decodificador da janela perdeu um quadro: pede um quadro-chave ao outro lado.
    pub(crate) fn pedir_quadro_chave(&self) {
        let alca = self.travar().as_ref().and_then(|a| a.alca.clone());
        if let Some(alca) = alca {
            alca.pedir_quadro_chave();
        }
    }

    /// Liga (só voz) para a conversa direta `para`.
    ///
    /// # Errors
    ///
    /// Os de [`Chamadas::ligar_com`].
    pub async fn ligar(&self, para: &str) -> Result<Ligacao, ErroChamada> {
        self.ligar_com(para, false).await
    }

    /// Liga para a conversa direta `para`; com `video`, já com a câmera ligada. Volta assim que a
    /// oferta sai; o resultado chega na [`Ligacao`] no atendimento ou, sem ele, quando a chamada
    /// acaba.
    ///
    /// # Errors
    ///
    /// [`ErroChamada::Invalido`] quando `para` não é conversa direta, [`ErroChamada::Ocupado`],
    /// [`ErroChamada::SemAudio`] e [`ErroChamada::Motor`].
    pub async fn ligar_com(&self, para: &str, video: bool) -> Result<Ligacao, ErroChamada> {
        let (chamadas, para) = (self.clone(), para.to_owned());
        separado(async move { chamadas.ligar_agora(&para, video).await }).await
    }

    async fn ligar_agora(&self, para: &str, video: bool) -> Result<Ligacao, ErroChamada> {
        let jid: Jid = para
            .parse()
            .ok()
            .filter(|j: &Jid| j.is_pn() || j.is_lid())
            .ok_or_else(|| ErroChamada::Invalido(format!("{para} não é uma conversa direta")))?;
        let em = self.nucleo.servico.relogio().agora().as_second();
        {
            let mut ativa = self.travar();
            if ativa.is_some() {
                return Err(ErroChamada::Ocupado);
            }
            let mut nova = Ativa::nova(String::new(), para.to_owned(), true, em, Fase::Chamando);
            nova.video = video;
            nova.camera = video;
            *ativa = Some(nova);
        }
        let reserva = |a: &Ativa| a.id.is_empty();
        let canais = match self.nucleo.ponta.abrir(para, true).await {
            Ok(canais) => canais,
            Err(motivo) => {
                self.tirar(reserva);
                return Err(ErroChamada::SemAudio(motivo));
            }
        };
        let canais_video = if video {
            self.travar()
                .as_mut()
                .filter(|a| reserva(a))
                .map(|a| a.ponte().canais())
        } else {
            None
        };
        let alca: Arc<dyn AlcaChamada> = match self
            .nucleo
            .servico
            .motor()
            .ligar(&jid, canais, canais_video)
            .await
        {
            Ok(alca) => Arc::from(alca),
            Err(erro) => {
                self.tirar(reserva);
                return Err(ErroChamada::Motor(erro));
            }
        };
        let id = alca.id().to_owned();
        let (enviar, resultado) = oneshot::channel();
        let estado = {
            let mut ativa = self.travar();
            let a = ativa
                .as_mut()
                .filter(|a| reserva(a))
                .expect("a reserva da chamada feita só sai por esta função");
            a.id.clone_from(&id);
            a.alca = Some(Arc::clone(&alca));
            a.resultado = Some(enviar);
            a.estado()
        };
        self.prazo_de_atender(id.clone());
        self.comecar(estado, alca).await;
        Ok(Ligacao { id, resultado })
    }

    /// A chamada atendida ou feita passa a valer: a alça é acompanhada e a ponta leva o áudio;
    /// sem quem o leve, ela é desligada.
    async fn comecar(&self, estado: EstadoChamada, alca: Arc<dyn AlcaChamada>) {
        let id = estado.id.clone();
        self.acompanhar(id.clone(), Arc::clone(&alca));
        let levada = self.nucleo.ponta.iniciada(&estado);
        self.publicar(estado);
        if !levada {
            log::warn!("chamada {id} sem quem leve o áudio: desligada");
            alca.desligar().await;
        }
    }

    /// Uma chamada começou a tocar.
    async fn chegou(&self, chamada: ChamadaRecebida) {
        let com = self.resolver(&chamada.de).await;
        let entrada = self.nucleo.ponta.entrada(&chamada, &com).await;
        if entrada == Entrada::Ignorar {
            travar(&self.nucleo.ignoradas).insert(chamada.id);
            return;
        }
        let tocando = if entrada == Entrada::Recusar {
            None
        } else {
            let mut ativa = self.travar();
            ativa.is_none().then(|| {
                let mut nova = Ativa::nova(
                    chamada.id.clone(),
                    com.clone(),
                    false,
                    chamada.em,
                    Fase::Tocando,
                );
                if chamada.video {
                    nova.video = true;
                    nova.camera_do_outro = true;
                    nova.ponte();
                }
                let estado = nova.estado();
                *ativa = Some(nova);
                estado
            })
        };
        let Some(estado) = tocando else {
            // Recusada pela ponta, ou chegou durante outra chamada.
            if let Err(erro) = self.nucleo.servico.motor().recusar(&chamada.id).await {
                log::warn!("erro ao recusar a chamada {}: {erro}", chamada.id);
            }
            self.registrar(RegistroChamada {
                conversa: com,
                id: chamada.id,
                de_mim: false,
                em: chamada.em,
                situacao: SituacaoChamada::Perdida,
                duracao: 0,
                video: chamada.video,
            })
            .await;
            return;
        };
        self.publicar(estado);
        self.prazo_do_toque(chamada.id.clone());
        if entrada == Entrada::Atender {
            // Numa tarefa própria: montar o áudio não segura a fila do gravador.
            let chamadas = self.clone();
            tokio::spawn(async move {
                if let Err(erro) = chamadas.atender_agora(&chamada.id, false).await {
                    log::warn!("erro ao atender a chamada {}: {erro}", chamada.id);
                }
            });
        }
    }

    /// A chamada que tocava acabou sem ser atendida aqui (desistência, outro aparelho).
    async fn parou_de_tocar(&self, id: &str, de: &Jid, em: i64, motivo: MotivoFim) {
        let situacao = match motivo {
            MotivoFim::AtendidaEmOutro => SituacaoChamada::Atendida,
            MotivoFim::RecusadaEmOutro | MotivoFim::Recusada => SituacaoChamada::Recusada,
            MotivoFim::Perdida | MotivoFim::Desligou | MotivoFim::Queda => SituacaoChamada::Perdida,
        };
        let (tirada, cuidada) = {
            let mut ativa = self.travar();
            match ativa.as_mut() {
                Some(a) if a.tocando_livre(id) => (self.retirar(&mut ativa), true),
                Some(a) if a.toca(id) => {
                    // Quem fez o pedido conclui com este fim, se o pedido falhar.
                    a.fim.get_or_insert(situacao);
                    (None, true)
                }
                // Atendida ou feita aqui: quem conclui é a alça.
                Some(a) if a.id == id => (None, true),
                _ => (None, travar(&self.nucleo.encerrando).contains(id)),
            }
        };
        if let Some(ativa) = tirada {
            self.concluir(ativa, situacao, 0).await;
            return;
        }
        if cuidada || travar(&self.nucleo.ignoradas).remove(id) {
            return;
        }
        // Já registrada (ocupado, prazo do toque) ou de antes desta subida: o histórico decide.
        let com = self.resolver(de).await;
        self.registrar(RegistroChamada {
            conversa: com,
            id: id.to_owned(),
            de_mim: false,
            em,
            situacao,
            duracao: 0,
            video: false,
        })
        .await;
    }

    /// Repassa os eventos da alça até o fim da chamada.
    fn acompanhar(&self, id: String, alca: Arc<dyn AlcaChamada>) {
        let chamadas = self.clone();
        tokio::spawn(async move {
            let eventos = alca.eventos();
            let mut motivo = MotivoFim::Queda;
            while let Ok(evento) = eventos.recv().await {
                match evento {
                    EventoChamada::Conectada => chamadas.conectou(&id),
                    EventoChamada::VideoDoOutroLado(ligada) => {
                        chamadas.mudar(&id, |a| {
                            a.camera_do_outro = ligada;
                            a.pedido_de_video = false;
                            a.video |= ligada;
                        });
                    }
                    EventoChamada::PedidoDeVideo => {
                        chamadas.mudar(&id, |a| a.pedido_de_video = true);
                    }
                    EventoChamada::QuadroChave => {
                        if let Some(ponte) = chamadas.ponte_video() {
                            ponte.pedir_quadro_chave();
                        }
                    }
                    EventoChamada::Encerrada(fim) => {
                        motivo = fim;
                        break;
                    }
                }
            }
            chamadas.acabou(&id, motivo).await;
        });
    }

    /// Muda a chamada `id` e publica o estado novo.
    fn mudar(&self, id: &str, mudanca: impl FnOnce(&mut Ativa)) {
        let estado = {
            let mut ativa = self.travar();
            ativa.as_mut().filter(|a| a.id == id).map(|a| {
                mudanca(a);
                a.estado()
            })
        };
        if let Some(estado) = estado {
            self.publicar(estado);
        }
    }

    fn conectou(&self, id: &str) {
        let agora = self.nucleo.servico.relogio().agora().as_second();
        let estado = {
            let mut ativa = self.travar();
            ativa.as_mut().filter(|a| a.id == id).map(|a| {
                a.conectada.get_or_insert((Instant::now(), agora));
                a.fase = Fase::EmChamada;
                // Quem ligou sabe do atendimento já, sem esperar a conversa acabar.
                if let Some(enviar) = a.resultado.take() {
                    let _ = enviar.send(ResultadoLigacao::Atendida);
                }
                a.estado()
            })
        };
        if let Some(estado) = estado {
            self.nucleo.ponta.conectada(&estado);
            self.publicar(estado);
        }
    }

    /// A alça avisou o fim da chamada.
    async fn acabou(&self, id: &str, motivo: MotivoFim) {
        let Some(ativa) = self.tirar(|a| a.id == id) else {
            return;
        };
        let (situacao, duracao) = match ativa.conectada {
            Some((desde, _)) => (
                SituacaoChamada::Atendida,
                i64::try_from(desde.elapsed().as_secs()).unwrap_or(i64::MAX),
            ),
            None if ativa.de_mim && motivo == MotivoFim::Recusada => (SituacaoChamada::Recusada, 0),
            None => (SituacaoChamada::Perdida, 0),
        };
        self.concluir_por(ativa, situacao, duracao, motivo).await;
    }

    /// Depois de [`PRAZO_TOQUE`], a chamada que ainda toca aqui fica perdida.
    fn prazo_do_toque(&self, id: String) {
        let chamadas = self.clone();
        // O prazo conta de agora, não de quando a tarefa rodar.
        let fim = Instant::now() + PRAZO_TOQUE;
        tokio::spawn(async move {
            tokio::time::sleep_until(fim).await;
            let tirada = {
                let mut ativa = chamadas.travar();
                match ativa.as_mut() {
                    Some(a) if a.tocando_livre(&id) => chamadas.retirar(&mut ativa),
                    Some(a) if a.toca(&id) => {
                        a.fim.get_or_insert(SituacaoChamada::Perdida);
                        None
                    }
                    _ => None,
                }
            };
            if let Some(ativa) = tirada {
                chamadas.concluir(ativa, SituacaoChamada::Perdida, 0).await;
            }
        });
    }

    /// Depois de [`PRAZO_ATENDER`], a chamada feita sem áudio conectado é desligada.
    fn prazo_de_atender(&self, id: String) {
        let chamadas = self.clone();
        let fim = Instant::now() + PRAZO_ATENDER;
        tokio::spawn(async move {
            tokio::time::sleep_until(fim).await;
            let alca = chamadas
                .travar()
                .as_ref()
                .filter(|a| a.id == id && a.conectada.is_none())
                .and_then(|a| a.alca.clone());
            if let Some(alca) = alca {
                alca.desligar().await;
            }
        });
    }

    /// Grava a chamada que acabou e, com a linha já na conversa, entrega o resultado, avisa a
    /// ponta e publica o fim.
    async fn concluir(&self, ativa: Ativa, situacao: SituacaoChamada, duracao: i64) {
        self.concluir_por(ativa, situacao, duracao, motivo_de(situacao))
            .await;
    }

    /// O [`Chamadas::concluir`] com o motivo do motor.
    async fn concluir_por(
        &self,
        mut ativa: Ativa,
        situacao: SituacaoChamada,
        duracao: i64,
        motivo: MotivoFim,
    ) {
        let estado = ativa.estado_como("encerrada");
        if let Some(ponte) = ativa.ponte.take() {
            ponte.encerrar();
        }
        self.registrar(RegistroChamada {
            conversa: ativa.com.clone(),
            id: ativa.id.clone(),
            de_mim: ativa.de_mim,
            em: ativa.em,
            situacao,
            duracao,
            video: ativa.video,
        })
        .await;
        travar(&self.nucleo.encerrando).remove(&ativa.id);
        if let Some(enviar) = ativa.resultado.take() {
            let resultado = match situacao {
                SituacaoChamada::Atendida => ResultadoLigacao::Atendida,
                SituacaoChamada::Recusada => ResultadoLigacao::Recusada,
                SituacaoChamada::Perdida => ResultadoLigacao::NaoAtendida,
            };
            // Quem ligou pode ter desistido de esperar o resultado.
            let _ = enviar.send(resultado);
        }
        self.nucleo.ponta.encerrada(&ativa.id, situacao, motivo);
        self.publicar(estado);
        self.nucleo.concluida.notify_waiters();
    }

    /// Grava a linha da chamada e, quando é nova, publica a mensagem e a conversa.
    async fn registrar(&self, registro: RegistroChamada) {
        let (conversa, id) = (registro.conversa.clone(), registro.id.clone());
        let banco = self.nucleo.servico.banco();
        match banco.usar(move |h| h.gravar_chamada(&registro)).await {
            Ok(true) => {}
            Ok(false) => return,
            Err(erro) => {
                log::error!("erro ao gravar a chamada {id}: {erro}");
                return;
            }
        }
        self.nucleo.servico.publicar_mensagem(&conversa, &id).await;
    }

    /// A conversa de quem liga: o telefone, quando o `@lid` tem número conhecido.
    async fn resolver(&self, de: &Jid) -> String {
        let texto = de.to_string();
        if !de.is_lid() {
            return texto;
        }
        // Como a conversa direta do gravador: o par que o motor conhece, depois o banco.
        if let Ok(Some(par)) = self.nucleo.servico.motor().par_lid(de).await
            && par.telefone.server == Server::Pn
        {
            return par.telefone.to_non_ad().to_string();
        }
        let lid = texto.clone();
        let numero = self
            .nucleo
            .servico
            .banco()
            .ler(move |h| Ok(h.numero_do_lid(&lid)))
            .await
            .unwrap_or_default();
        if numero.is_empty() {
            texto
        } else {
            format!("{numero}@s.whatsapp.net")
        }
    }

    fn publicar(&self, estado: EstadoChamada) {
        self.nucleo.servico.publicar(Evento::Chamada(estado));
    }

    /// Tira a chamada da conta quando `condicao` vale para ela.
    fn tirar(&self, condicao: impl FnOnce(&Ativa) -> bool) -> Option<Ativa> {
        let mut ativa = self.travar();
        if ativa.as_ref().is_some_and(condicao) {
            self.retirar(&mut ativa)
        } else {
            None
        }
    }

    /// Tira a chamada da conta, com a trava já tomada, e a marca como encerrando até o
    /// [`Chamadas::concluir`] gravar o registro.
    fn retirar(&self, ativa: &mut Option<Ativa>) -> Option<Ativa> {
        let tirada = ativa.take()?;
        if !tirada.id.is_empty() {
            travar(&self.nucleo.encerrando).insert(tirada.id.clone());
        }
        Some(tirada)
    }

    fn travar(&self) -> MutexGuard<'_, Option<Ativa>> {
        travar(&self.nucleo.ativa)
    }
}

/// O motivo do fim de uma chamada que acabou sem passar pela alça.
fn motivo_de(situacao: SituacaoChamada) -> MotivoFim {
    match situacao {
        SituacaoChamada::Atendida => MotivoFim::AtendidaEmOutro,
        SituacaoChamada::Recusada => MotivoFim::Recusada,
        SituacaoChamada::Perdida => MotivoFim::Perdida,
    }
}

/// Roda `pedido` numa tarefa própria e espera o fim: se quem espera desistir, o pedido termina
/// assim mesmo e deixa o estado coerente.
async fn separado<T: Send + 'static>(
    pedido: impl Future<Output = Result<T, ErroChamada>> + Send + 'static,
) -> Result<T, ErroChamada> {
    match tokio::spawn(pedido).await {
        Ok(resposta) => resposta,
        Err(erro) => match erro.try_into_panic() {
            Ok(panico) => std::panic::resume_unwind(panico),
            Err(_) => Err(ErroChamada::Encerrando),
        },
    }
}

impl Servidor {
    /// Acrescenta as rotas `/chamadas/*`; `pessoa` acrescenta também as que são só das contas de
    /// pessoa: ligar, a câmera e o WebSocket do vídeo.
    #[must_use]
    pub fn com_chamadas(self, chamadas: Chamadas, pessoa: bool) -> Self {
        let rota_video = video::rota_video(chamadas.clone());
        let chamadas = Arc::new(chamadas);
        let servidor = self.com_rotas(ROTAS_CHAMADAS, Arc::clone(&chamadas));
        if pessoa {
            servidor
                .com_rotas(ROTAS_DE_PESSOA, chamadas)
                .com_rota_avulsa("/chamadas/video", rota_video)
        } else {
            servidor
        }
    }
}
