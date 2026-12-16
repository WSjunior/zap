//! Chamadas de voz e de vídeo: a conversão dos eventos de chamada, as ofertas que estão tocando, a
//! alça de uma chamada atendida ou feita por esta conta e as pontas do vídeo.
//!
//! Os números de linha sem prefixo são de `wacore/src/types/call.rs` no commit fixado.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use whatsapp_rust::time::Timestamp;
use whatsapp_rust::types::call::{CallAction, ElsewhereOutcome, IncomingCall};
use whatsapp_rust::types::events::Event;
use whatsapp_rust::voip::{
    CallEvent, CallHandle, KeyframeUrgency, TimedVideoFrame, VideoFrame, VideoSource, VideoState,
    VideoUpgradeToken,
};
use whatsapp_rust::wacore::voip_control::MediaCloseReason;

use zap_motor_contrato::{
    AlcaChamada, CanaisVideo, ChamadaRecebida, ErroMotor, EventoChamada, EventoMotor, MotivoFim,
    QuadroRecebido, RELOGIO_VIDEO, async_trait,
};

use crate::traducao::erro_chamada;

/// Converte um evento de chamada; `None` para os outros eventos e para os de chamada que o serviço
/// não usa.
///
/// Fica de fora o `Terminate` de uma chamada que tocava: a whatsapp-rust já publica o desfecho
/// dela como `MissedCall` ou `CallEndedElsewhere` (`src/voip/call_ingress.rs:518-541`). O fim de
/// uma chamada atendida ou feita aqui, e a recusa de uma chamada feita aqui, chegam pela alça.
pub(crate) fn converter_chamada(evento: &Event) -> Option<EventoMotor> {
    match evento {
        Event::IncomingCall(chamada) => match &chamada.action {
            // A oferta offline ou já encerrada não toca: chega como `MissedCall` ou
            // `CallEndedElsewhere`.
            CallAction::Offer {
                call_id,
                call_creator,
                caller_pn,
                is_video,
                group_jid,
                ..
            } if !chamada.offline && !chamada.call_ended => {
                Some(EventoMotor::ChamadaRecebida(ChamadaRecebida {
                    id: call_id.clone(),
                    de: caller_pn.as_ref().unwrap_or(call_creator).to_non_ad(),
                    video: *is_video,
                    grupo: group_jid.is_some(),
                    em: chamada.timestamp.map_or(0, Timestamp::as_secs),
                }))
            }
            _ => None,
        },
        Event::MissedCall(perdida) => Some(EventoMotor::ChamadaEncerrada {
            id: perdida.call_id.clone(),
            de: perdida.from.to_non_ad(),
            em: perdida.timestamp.as_secs(),
            motivo: MotivoFim::Perdida,
        }),
        Event::CallEndedElsewhere(outro) => Some(EventoMotor::ChamadaEncerrada {
            id: outro.call_id.clone(),
            de: outro.from.to_non_ad(),
            em: outro.timestamp.as_secs(),
            motivo: match outro.outcome {
                ElsewhereOutcome::Rejected => MotivoFim::RecusadaEmOutro,
                // `Accepted` e o que a whatsapp-rust acrescentar.
                _ => MotivoFim::AtendidaEmOutro,
            },
        }),
        _ => None,
    }
}

/// As ofertas que estão tocando nesta conta, guardadas até atender, recusar ou acabar.
#[derive(Debug, Clone, Default)]
pub(crate) struct Ofertas(Arc<Mutex<HashMap<String, IncomingCall>>>);

impl Ofertas {
    /// Guarda a oferta ao vivo e esquece a chamada que acabou.
    pub(crate) fn observar(&self, evento: &Event) {
        match evento {
            Event::IncomingCall(chamada) => match &chamada.action {
                CallAction::Offer { call_id, .. } if !chamada.offline && !chamada.call_ended => {
                    self.travar().insert(call_id.clone(), (**chamada).clone());
                }
                CallAction::Terminate { call_id, .. } => {
                    self.travar().remove(call_id);
                }
                _ => {}
            },
            Event::MissedCall(perdida) => {
                self.travar().remove(&perdida.call_id);
            }
            Event::CallEndedElsewhere(outro) => {
                self.travar().remove(&outro.call_id);
            }
            _ => {}
        }
    }

    /// A oferta `id` está no registro.
    #[cfg(test)]
    pub(crate) fn tocando(&self, id: &str) -> bool {
        self.travar().contains_key(id)
    }

    /// Usa a oferta `id`, que está tocando, em `acao`: ela sai do registro enquanto a ação roda
    /// (outro `atender` do mesmo id não acha nada) e só volta a tocar quando a ação falha, porque
    /// a whatsapp-rust não encerra a oferta num atender ou recusar que não saiu.
    pub(crate) async fn usar<T, F>(
        &self,
        id: &str,
        acao: impl FnOnce(IncomingCall) -> F,
    ) -> Result<T, ErroMotor>
    where
        F: Future<Output = (IncomingCall, Result<T, ErroMotor>)>,
    {
        let oferta = self
            .travar()
            .remove(id)
            .ok_or_else(|| ErroMotor::PedidoInvalido(format!("a chamada {id} não está tocando")))?;
        let (oferta, resultado) = acao(oferta).await;
        if resultado.is_err() {
            self.travar().insert(id.to_owned(), oferta);
        }
        resultado
    }

    fn travar(&self) -> MutexGuard<'_, HashMap<String, IncomingCall>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// O que a alça viu da chamada até agora.
#[derive(Debug, Clone, Copy, Default)]
struct Observado {
    conectada: bool,
    falha: bool,
}

impl Observado {
    /// Registra um evento da mídia; devolve o que o serviço precisa saber: a primeira conexão e o
    /// vídeo do outro lado.
    fn observar(&mut self, evento: &CallEvent) -> Option<EventoChamada> {
        match evento {
            CallEvent::MediaConnected if !self.conectada => {
                self.conectada = true;
                return Some(EventoChamada::Conectada);
            }
            CallEvent::PeerVideoStateChanged { state, .. } => return video_do_outro_lado(*state),
            CallEvent::VideoKeyframeNeeded => return Some(EventoChamada::QuadroChave),
            CallEvent::RelayAllocateFailed(_)
            | CallEvent::RelayAllocateTimedOut
            | CallEvent::MediaSetupFailed(_)
            | CallEvent::RelayReconnectTimedOut
            | CallEvent::Closed(
                MediaCloseReason::RelayDisconnected
                | MediaCloseReason::SendFailed(_)
                | MediaCloseReason::SetupFailed(_),
            ) => self.falha = true,
            _ => {}
        }
        None
    }

    /// Como a chamada acabou, pelo que a alça viu. A whatsapp-rust não diz o motivo do fim; a recusa
    /// do outro lado chega no barramento de eventos, sem ordem garantida com o fim da alça, mas é o
    /// único jeito de uma chamada feita aqui acabar sem conectar, sem falha e sem ser desligada
    /// por esta conta.
    fn motivo_do_fim(self, saida: bool, desligada_aqui: bool) -> MotivoFim {
        if self.falha {
            MotivoFim::Queda
        } else if self.conectada || desligada_aqui {
            MotivoFim::Desligou
        } else if saida {
            MotivoFim::Recusada
        } else {
            // Atendida aqui, mas a mídia nunca conectou e ninguém desligou: a montagem caiu.
            MotivoFim::Queda
        }
    }
}

/// O que o estado do vídeo do outro lado quer dizer para o serviço; `None` nos estados de passagem.
fn video_do_outro_lado(estado: VideoState) -> Option<EventoChamada> {
    match estado {
        VideoState::UpgradeRequest | VideoState::UpgradeRequestV2 => {
            Some(EventoChamada::PedidoDeVideo)
        }
        VideoState::Enabled | VideoState::UpgradeAccept => {
            Some(EventoChamada::VideoDoOutroLado(true))
        }
        VideoState::Disabled
        | VideoState::Paused
        | VideoState::Stopped
        | VideoState::UpgradeCancel
        | VideoState::UpgradeCancelByTimeout => Some(EventoChamada::VideoDoOutroLado(false)),
        _ => None,
    }
}

/// A chamada já é de vídeo: a câmera desta conta parou, ou nunca ligou e a do outro lado está
/// ligada. Aí a câmera só religa (`resume_video`); senão, pede para passar a vídeo (`start_video`).
fn ja_e_video(estados: Option<(VideoState, VideoState)>) -> bool {
    matches!(
        estados,
        Some((VideoState::Stopped, _) | (_, VideoState::Enabled | VideoState::UpgradeAccept))
    )
}

/// O pedido de vídeo do outro lado que ainda espera resposta: o token que o aceita.
type PedidoPendente = Arc<Mutex<Option<VideoUpgradeToken>>>;

/// Uma chamada atendida ou feita por esta conta, sobre o `CallHandle` da whatsapp-rust.
pub(crate) struct AlcaWhatsApp {
    id: String,
    chamada: CallHandle,
    eventos: async_channel::Receiver<EventoChamada>,
    desligada_aqui: Arc<AtomicBool>,
    pedido: PedidoPendente,
}

impl AlcaWhatsApp {
    /// Embrulha a chamada e põe numa tarefa a tradução dos eventos dela.
    pub(crate) fn nova(chamada: CallHandle, saida: bool) -> Self {
        let (envio, eventos) = async_channel::unbounded();
        let desligada_aqui = Arc::new(AtomicBool::new(false));
        let pedido = PedidoPendente::default();
        tokio::spawn(acompanhar(
            chamada.clone(),
            saida,
            Arc::clone(&desligada_aqui),
            Arc::clone(&pedido),
            envio,
        ));
        Self {
            id: chamada.call_id().to_owned(),
            chamada,
            eventos,
            desligada_aqui,
            pedido,
        }
    }
}

/// Repassa os eventos da chamada até ela acabar e então publica o fim, com o motivo.
async fn acompanhar(
    chamada: CallHandle,
    saida: bool,
    desligada_aqui: Arc<AtomicBool>,
    pedido: PedidoPendente,
    envio: async_channel::Sender<EventoChamada>,
) {
    let mut visto = Observado::default();
    if let Some(mut eventos) = chamada.take_events() {
        let fim = chamada.wait_ended();
        tokio::pin!(fim);
        loop {
            tokio::select! {
                () = &mut fim => break,
                evento = eventos.recv() => match evento {
                    Ok(evento) => {
                        guardar_pedido(&pedido, &evento);
                        if let Some(publicar) = visto.observar(&evento) {
                            let _ = envio.send(publicar).await;
                        }
                    }
                    // A fonte de eventos fechou: só falta esperar o fim.
                    Err(_) => {
                        fim.await;
                        break;
                    }
                },
            }
        }
        // Eventos que chegaram junto com o fim (`Closed` da queda, por exemplo).
        while let Ok(evento) = eventos.try_recv() {
            if let Some(publicar) = visto.observar(&evento) {
                let _ = envio.send(publicar).await;
            }
        }
    } else {
        chamada.wait_ended().await;
    }
    let motivo = visto.motivo_do_fim(saida, desligada_aqui.load(Ordering::SeqCst));
    let _ = envio.send(EventoChamada::Encerrada(motivo)).await;
}

/// Guarda o token do pedido de vídeo do outro lado; qualquer outro estado do vídeo dele encerra o
/// pedido (ele desistiu, ou o vídeo já começou).
fn guardar_pedido(pedido: &PedidoPendente, evento: &CallEvent) {
    if let CallEvent::PeerVideoStateChanged {
        state,
        upgrade_token,
        ..
    } = evento
    {
        let novo = match state {
            VideoState::UpgradeRequest | VideoState::UpgradeRequestV2 => *upgrade_token,
            _ => None,
        };
        *pedido.lock().unwrap_or_else(PoisonError::into_inner) = novo;
    }
}

/// A câmera desta conta, para a whatsapp-rust: os quadros já comprimidos, com o tempo de captura.
struct FonteCamera {
    quadros: async_channel::Receiver<TimedVideoFrame>,
    passo: u32,
    /// A entrada sem tempo, que a whatsapp-rust não usa quando há a com tempo: fica fechada.
    sem_tempo: async_channel::Receiver<Vec<u8>>,
}

impl VideoSource for FonteCamera {
    fn frames(&self) -> async_channel::Receiver<Vec<u8>> {
        self.sem_tempo.clone()
    }

    fn timed_frames(&self) -> Option<async_channel::Receiver<TimedVideoFrame>> {
        Some(self.quadros.clone())
    }

    fn rtp_timestamp_stride(&self) -> u32 {
        self.passo
    }
}

/// As pontas do vídeo para a whatsapp-rust, a partir dos canais do serviço: duas tarefas levam os
/// quadros de um tipo ao outro e acabam quando qualquer lado fecha.
pub(crate) fn pontas_de_video(
    video: CanaisVideo,
) -> (impl VideoSource, async_channel::Sender<VideoFrame>) {
    let (para_motor, quadros) = async_channel::bounded(8);
    let camera = video.camera;
    tokio::spawn(async move {
        while let Ok(quadro) = camera.recv().await {
            let quadro = TimedVideoFrame::builder()
                .data(quadro.dados)
                .timestamp(quadro.tempo)
                .build();
            if para_motor.send(quadro).await.is_err() {
                break;
            }
        }
    });
    let (saida, do_motor) = async_channel::bounded::<VideoFrame>(8);
    let tela = video.tela;
    tokio::spawn(async move {
        while let Ok(quadro) = do_motor.recv().await {
            let recebido = QuadroRecebido {
                dados: quadro.data,
                chave: quadro.keyframe,
                orientacao: quadro.orientation,
            };
            // Sem janela olhando, a fila enche e o quadro se perde, como na biblioteca.
            if let Err(async_channel::TrySendError::Closed(_)) = tela.try_send(recebido) {
                break;
            }
        }
    });
    let fonte = FonteCamera {
        quadros,
        passo: RELOGIO_VIDEO / video.quadros_por_segundo.max(1),
        sem_tempo: async_channel::bounded(1).1,
    };
    (fonte, saida)
}

#[async_trait]
impl AlcaChamada for AlcaWhatsApp {
    fn id(&self) -> &str {
        &self.id
    }

    async fn mudo(&self, mudo: bool) -> Result<(), ErroMotor> {
        self.chamada.set_muted(mudo).await.map_err(erro_chamada)
    }

    async fn desligar(&self) {
        self.desligada_aqui.store(true, Ordering::SeqCst);
        let _ = self.chamada.terminate().await;
    }

    async fn ligar_camera(&self, video: CanaisVideo) -> Result<(), ErroMotor> {
        let pedido = self
            .pedido
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(token) = pedido {
            let (fonte, tela) = pontas_de_video(video);
            return self
                .chamada
                .accept_video(token, fonte, tela)
                .await
                .map_err(erro_chamada);
        }
        let (fonte, tela) = pontas_de_video(video);
        let resultado = if ja_e_video(self.chamada.video_states()) {
            self.chamada.resume_video(fonte, tela).await
        } else {
            self.chamada.start_video(fonte, tela).await
        };
        resultado.map_err(erro_chamada)
    }

    async fn desligar_camera(&self) -> Result<(), ErroMotor> {
        self.chamada.stop_video().await.map_err(erro_chamada)
    }

    fn pedir_quadro_chave(&self) {
        self.chamada
            .request_peer_keyframe(KeyframeUrgency::Coalesced);
    }

    fn eventos(&self) -> async_channel::Receiver<EventoChamada> {
        self.eventos.clone()
    }
}

#[cfg(test)]
mod tests {
    use wacore_binary::Jid;
    use whatsapp_rust::time::Timestamp;
    use whatsapp_rust::types::call::{
        CallAction, CallEndedElsewhere, ElsewhereOutcome, IncomingCall, MissedCall, MissedReason,
    };
    use whatsapp_rust::types::events::Event;

    use whatsapp_rust::voip::CallEvent;
    use whatsapp_rust::wacore::voip_control::MediaCloseReason;

    use zap_motor_contrato::{ChamadaRecebida, ErroMotor, EventoChamada, EventoMotor, MotivoFim};

    use super::converter_chamada;

    const EM: i64 = 1_797_350_000;

    fn telefone_com_aparelho() -> Jid {
        "5511900000001:7@s.whatsapp.net".parse().unwrap()
    }

    fn oferta(caller_pn: Option<Jid>, criador: Jid, video: bool, grupo: Option<Jid>) -> Event {
        let chamada = IncomingCall::builder()
            .from(criador.clone())
            .stanza_id("S1".to_owned())
            .timestamp(Timestamp::from_secs(EM).unwrap())
            .offline(false)
            .action(CallAction::Offer {
                call_id: "C1".to_owned(),
                call_creator: criador,
                caller_pn,
                caller_country_code: None,
                device_class: None,
                joinable: false,
                is_video: video,
                audio: Vec::new(),
                group_jid: grupo,
            })
            .build();
        Event::IncomingCall(Box::new(chamada))
    }

    #[test]
    fn chamada_oferta_de_telefone_sai_sem_aparelho() {
        let evento = oferta(None, telefone_com_aparelho(), false, None);
        assert_eq!(
            converter_chamada(&evento),
            Some(EventoMotor::ChamadaRecebida(ChamadaRecebida {
                id: "C1".to_owned(),
                de: Jid::pn("5511900000001"),
                video: false,
                grupo: false,
                em: 1_797_350_000,
            }))
        );
    }

    #[test]
    fn chamada_oferta_de_lid_usa_o_telefone_que_vem_junto() {
        let criador: Jid = "111:3@lid".parse().unwrap();
        let evento = oferta(Some(telefone_com_aparelho()), criador, false, None);
        let Some(EventoMotor::ChamadaRecebida(recebida)) = converter_chamada(&evento) else {
            panic!("a oferta não virou ChamadaRecebida");
        };
        assert_eq!(recebida.de, Jid::pn("5511900000001"));
    }

    #[test]
    fn chamada_oferta_de_lid_sem_telefone_mantem_o_lid() {
        let criador: Jid = "111:3@lid".parse().unwrap();
        let evento = oferta(None, criador, false, None);
        let Some(EventoMotor::ChamadaRecebida(recebida)) = converter_chamada(&evento) else {
            panic!("a oferta não virou ChamadaRecebida");
        };
        assert_eq!(recebida.de, Jid::lid("111"));
    }

    #[test]
    fn chamada_oferta_de_video_em_grupo_marca_os_dois() {
        let evento = oferta(
            None,
            telefone_com_aparelho(),
            true,
            Some(Jid::group("1203630001")),
        );
        let Some(EventoMotor::ChamadaRecebida(recebida)) = converter_chamada(&evento) else {
            panic!("a oferta não virou ChamadaRecebida");
        };
        assert!(recebida.video && recebida.grupo);
    }

    #[test]
    fn chamada_perdida_vira_encerrada_perdida() {
        let evento = Event::MissedCall(MissedCall::new(
            telefone_com_aparelho(),
            "C1".to_owned(),
            Timestamp::from_secs(EM).unwrap(),
            MissedReason::Remote,
        ));
        assert_eq!(
            converter_chamada(&evento),
            Some(EventoMotor::ChamadaEncerrada {
                id: "C1".to_owned(),
                de: Jid::pn("5511900000001"),
                em: 1_797_350_000,
                motivo: MotivoFim::Perdida,
            })
        );
    }

    #[test]
    fn chamada_resolvida_em_outro_aparelho_diz_qual_desfecho() {
        let evento = |desfecho| {
            Event::CallEndedElsewhere(CallEndedElsewhere::new(
                telefone_com_aparelho(),
                "C1".to_owned(),
                Timestamp::from_secs(EM).unwrap(),
                desfecho,
            ))
        };
        let motivo = |e| match converter_chamada(&e) {
            Some(EventoMotor::ChamadaEncerrada { motivo, .. }) => motivo,
            outro => panic!("esperava ChamadaEncerrada, veio {outro:?}"),
        };
        assert_eq!(
            motivo(evento(ElsewhereOutcome::Accepted)),
            MotivoFim::AtendidaEmOutro
        );
        assert_eq!(
            motivo(evento(ElsewhereOutcome::Rejected)),
            MotivoFim::RecusadaEmOutro
        );
    }

    #[test]
    fn chamada_terminate_e_reject_ficam_de_fora() {
        let criador = telefone_com_aparelho();
        let terminate = IncomingCall::builder()
            .from(criador.clone())
            .stanza_id("S2".to_owned())
            .offline(false)
            .action(CallAction::Terminate {
                call_id: "C1".to_owned(),
                call_creator: criador.clone(),
                reason: None,
                duration: None,
                audio_duration: None,
            })
            .build();
        let reject = IncomingCall::builder()
            .from(criador.clone())
            .stanza_id("S3".to_owned())
            .offline(false)
            .action(CallAction::Reject {
                call_id: "C1".to_owned(),
                call_creator: criador,
                reason: None,
            })
            .build();
        assert_eq!(
            converter_chamada(&Event::IncomingCall(Box::new(terminate))),
            None
        );
        assert_eq!(
            converter_chamada(&Event::IncomingCall(Box::new(reject))),
            None
        );
    }

    fn com_ofertas() -> (super::Ofertas, Event) {
        (
            super::Ofertas::default(),
            oferta(None, telefone_com_aparelho(), false, None),
        )
    }

    #[tokio::test]
    async fn chamada_oferta_fica_guardada_e_sai_quando_a_acao_da_certo() {
        let (ofertas, evento) = com_ofertas();
        ofertas.observar(&evento);

        let atendida = ofertas
            .usar("C1", |oferta| async move {
                let id = oferta.action.call_id().to_owned();
                (oferta, Ok(id))
            })
            .await;

        assert_eq!(atendida.ok().as_deref(), Some("C1"));
        assert!(
            !ofertas.tocando("C1"),
            "a oferta atendida não pode ser atendida duas vezes"
        );
        assert!(matches!(
            ofertas.usar("C1", |o| async move { (o, Ok(())) }).await,
            Err(ErroMotor::PedidoInvalido(_))
        ));
    }

    #[tokio::test]
    async fn chamada_oferta_volta_a_tocar_quando_a_acao_falha() {
        let (ofertas, evento) = com_ofertas();
        ofertas.observar(&evento);

        let falhou = ofertas
            .usar("C1", |oferta| async move {
                (oferta, Err::<(), _>(ErroMotor::Desconectado))
            })
            .await;

        assert!(matches!(falhou, Err(ErroMotor::Desconectado)));
        assert!(
            ofertas.tocando("C1"),
            "o recusar seguinte ainda acha a oferta"
        );
    }

    #[test]
    fn chamada_oferta_perdida_sai_do_registro() {
        let (ofertas, evento) = com_ofertas();
        ofertas.observar(&evento);
        ofertas.observar(&Event::MissedCall(MissedCall::new(
            telefone_com_aparelho(),
            "C1".to_owned(),
            Timestamp::from_secs(EM).unwrap(),
            MissedReason::Remote,
        )));
        assert!(!ofertas.tocando("C1"));
    }

    #[test]
    fn chamada_oferta_offline_nao_e_guardada() {
        let ofertas = super::Ofertas::default();
        let Event::IncomingCall(mut chamada) = oferta(None, telefone_com_aparelho(), false, None)
        else {
            unreachable!()
        };
        chamada.offline = true;
        ofertas.observar(&Event::IncomingCall(chamada));
        assert!(!ofertas.tocando("C1"));
    }

    #[test]
    fn chamada_conectada_e_avisada_uma_vez() {
        let mut visto = super::Observado::default();
        assert_eq!(visto.observar(&CallEvent::RelayAllocated), None);
        assert_eq!(
            visto.observar(&CallEvent::MediaConnected),
            Some(EventoChamada::Conectada)
        );
        assert_eq!(visto.observar(&CallEvent::MediaConnected), None);
    }

    #[test]
    fn chamada_motivo_do_fim_pelo_que_a_alca_viu() {
        let conectada = {
            let mut v = super::Observado::default();
            v.observar(&CallEvent::MediaConnected);
            v
        };
        let caiu = {
            let mut v = conectada;
            v.observar(&CallEvent::Closed(MediaCloseReason::RelayDisconnected));
            v
        };
        let falhou_montagem = {
            let mut v = super::Observado::default();
            v.observar(&CallEvent::RelayAllocateTimedOut);
            v
        };
        let nada = super::Observado::default();

        // (visto, saída, desligada aqui) -> motivo
        assert_eq!(conectada.motivo_do_fim(false, false), MotivoFim::Desligou);
        assert_eq!(conectada.motivo_do_fim(true, true), MotivoFim::Desligou);
        assert_eq!(caiu.motivo_do_fim(true, false), MotivoFim::Queda);
        assert_eq!(falhou_montagem.motivo_do_fim(true, false), MotivoFim::Queda);
        assert_eq!(nada.motivo_do_fim(true, false), MotivoFim::Recusada);
        assert_eq!(nada.motivo_do_fim(true, true), MotivoFim::Desligou);
        assert_eq!(nada.motivo_do_fim(false, false), MotivoFim::Queda);
    }

    fn video_do_outro(estado: whatsapp_rust::voip::VideoState, token: bool) -> CallEvent {
        CallEvent::PeerVideoStateChanged {
            source: telefone_com_aparelho(),
            call_creator: telefone_com_aparelho(),
            state: estado,
            orientation: None,
            upgrade_token: token.then(|| {
                whatsapp_rust::voip::VideoUpgradeToken::builder()
                    .generation(1)
                    .epoch(2)
                    .build()
            }),
        }
    }

    #[test]
    fn chamada_video_do_outro_lado_vira_pedido_liga_desliga_e_quadro_chave() {
        use whatsapp_rust::voip::VideoState;

        let mut visto = super::Observado::default();
        let casos = [
            (
                VideoState::UpgradeRequestV2,
                Some(EventoChamada::PedidoDeVideo),
            ),
            (
                VideoState::UpgradeRequest,
                Some(EventoChamada::PedidoDeVideo),
            ),
            (
                VideoState::Enabled,
                Some(EventoChamada::VideoDoOutroLado(true)),
            ),
            (
                VideoState::UpgradeAccept,
                Some(EventoChamada::VideoDoOutroLado(true)),
            ),
            (
                VideoState::Stopped,
                Some(EventoChamada::VideoDoOutroLado(false)),
            ),
            (
                VideoState::UpgradeCancel,
                Some(EventoChamada::VideoDoOutroLado(false)),
            ),
            (VideoState::UpgradeReject, None),
        ];
        for (estado, esperado) in casos {
            assert_eq!(
                visto.observar(&video_do_outro(estado, false)),
                esperado,
                "{estado:?}"
            );
        }
        assert_eq!(
            visto.observar(&CallEvent::VideoKeyframeNeeded),
            Some(EventoChamada::QuadroChave)
        );
    }

    #[test]
    fn chamada_pedido_de_video_guarda_o_token_ate_outro_estado() {
        use whatsapp_rust::voip::VideoState;

        let pedido = super::PedidoPendente::default();
        super::guardar_pedido(&pedido, &video_do_outro(VideoState::UpgradeRequestV2, true));
        let token = pedido.lock().expect("trava").expect("token guardado");
        assert_eq!((token.generation, token.epoch), (1, 2));
        super::guardar_pedido(&pedido, &CallEvent::MediaConnected);
        assert!(
            pedido.lock().expect("trava").is_some(),
            "outro evento não mexe"
        );
        super::guardar_pedido(&pedido, &video_do_outro(VideoState::UpgradeCancel, false));
        assert!(pedido.lock().expect("trava").is_none());
    }

    #[test]
    fn chamada_camera_so_religa_quando_a_chamada_ja_e_de_video() {
        use whatsapp_rust::voip::VideoState::{Disabled, Enabled, Stopped};

        assert!(super::ja_e_video(Some((Stopped, Disabled))));
        assert!(super::ja_e_video(Some((Disabled, Enabled))));
        assert!(!super::ja_e_video(Some((Disabled, Disabled))));
        assert!(!super::ja_e_video(None));
    }
}
