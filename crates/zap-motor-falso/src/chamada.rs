//! A chamada de voz falsa: o teste faz o papel do outro lado e do motor.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use wacore_binary::Jid;

use zap_motor_contrato::{
    AlcaChamada, CanaisAudio, ErroMotor, EventoChamada, MotivoFim, async_trait,
};

/// Uma chamada atendida ou feita pelo [`MotorFalso`](crate::MotorFalso), vista pelo teste.
///
/// O teste decide quando ela conecta e como acaba, lê o que o serviço manda ao microfone e
/// escreve o que o outro lado fala no alto-falante.
#[derive(Debug)]
pub struct ChamadaFalsa {
    id: String,
    com: Jid,
    saida: bool,
    canais: CanaisAudio,
    eventos: async_channel::Sender<EventoChamada>,
    recebidos: async_channel::Receiver<EventoChamada>,
    mudo: AtomicBool,
    desligada: AtomicBool,
    encerrada: AtomicBool,
}

impl ChamadaFalsa {
    pub(crate) fn nova(id: String, com: Jid, saida: bool, canais: CanaisAudio) -> Arc<Self> {
        let (eventos, recebidos) = async_channel::unbounded();
        Arc::new(Self {
            id,
            com,
            saida,
            canais,
            eventos,
            recebidos,
            mudo: AtomicBool::new(false),
            desligada: AtomicBool::new(false),
            encerrada: AtomicBool::new(false),
        })
    }

    /// ID da chamada.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// A outra ponta: quem ligou ou para quem esta conta ligou.
    pub fn com(&self) -> &Jid {
        &self.com
    }

    /// A chamada foi feita por esta conta (`ligar`), não atendida.
    pub fn saida(&self) -> bool {
        self.saida
    }

    /// O áudio passa a correr: publica [`EventoChamada::Conectada`].
    pub fn conectar(&self) {
        if !self.encerrada.load(Ordering::SeqCst) {
            // O canal só fecha com a chamada encerrada, conferida acima.
            let _ = self.eventos.try_send(EventoChamada::Conectada);
        }
    }

    /// A chamada acaba do lado de lá (ou cai): publica [`EventoChamada::Encerrada`]. Chamada já
    /// encerrada não publica de novo.
    pub fn encerrar(&self, motivo: MotivoFim) {
        if !self.encerrada.swap(true, Ordering::SeqCst) {
            let _ = self.eventos.try_send(EventoChamada::Encerrada(motivo));
            self.eventos.close();
        }
    }

    /// O que o serviço manda para o outro lado.
    pub fn microfone(&self) -> async_channel::Receiver<Vec<i16>> {
        self.canais.microfone.clone()
    }

    /// Onde o teste escreve o que o outro lado fala.
    pub fn alto_falante(&self) -> async_channel::Sender<Vec<i16>> {
        self.canais.alto_falante.clone()
    }

    /// O último estado de mudo pedido pela alça.
    pub fn mudo(&self) -> bool {
        self.mudo.load(Ordering::SeqCst)
    }

    /// A alça pediu para desligar.
    pub fn desligada(&self) -> bool {
        self.desligada.load(Ordering::SeqCst)
    }
}

/// A alça que o [`MotorFalso`](crate::MotorFalso) devolve ao serviço.
pub(crate) struct AlcaFalsa(pub(crate) Arc<ChamadaFalsa>);

#[async_trait]
impl AlcaChamada for AlcaFalsa {
    fn id(&self) -> &str {
        &self.0.id
    }

    async fn mudo(&self, mudo: bool) -> Result<(), ErroMotor> {
        if self.0.encerrada.load(Ordering::SeqCst) {
            return Err(ErroMotor::PedidoInvalido(format!(
                "a chamada {} já acabou",
                self.0.id
            )));
        }
        self.0.mudo.store(mudo, Ordering::SeqCst);
        Ok(())
    }

    async fn desligar(&self) {
        if !self.0.encerrada.load(Ordering::SeqCst) {
            self.0.desligada.store(true, Ordering::SeqCst);
        }
        self.0.encerrar(MotivoFim::Desligou);
    }

    fn eventos(&self) -> async_channel::Receiver<EventoChamada> {
        self.0.recebidos.clone()
    }
}
