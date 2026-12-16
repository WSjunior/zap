//! A chamada falsa, de voz ou de vídeo: o teste faz o papel do outro lado e do motor.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use wacore_binary::Jid;

use zap_motor_contrato::{
    AlcaChamada, CanaisAudio, CanaisVideo, ErroMotor, EventoChamada, MotivoFim, async_trait,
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
    /// O vídeo da câmera ligada; sai quando ela desliga.
    video: Mutex<Option<CanaisVideo>>,
    eventos: async_channel::Sender<EventoChamada>,
    recebidos: async_channel::Receiver<EventoChamada>,
    mudo: AtomicBool,
    desligada: AtomicBool,
    encerrada: AtomicBool,
    quadros_chave: AtomicUsize,
}

impl ChamadaFalsa {
    pub(crate) fn nova(
        id: String,
        com: Jid,
        saida: bool,
        canais: CanaisAudio,
        video: Option<CanaisVideo>,
    ) -> Arc<Self> {
        let (eventos, recebidos) = async_channel::unbounded();
        Arc::new(Self {
            id,
            com,
            saida,
            canais,
            video: Mutex::new(video),
            eventos,
            recebidos,
            mudo: AtomicBool::new(false),
            desligada: AtomicBool::new(false),
            encerrada: AtomicBool::new(false),
            quadros_chave: AtomicUsize::new(0),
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

    /// Publica um evento do outro lado ou do motor ([`EventoChamada::VideoDoOutroLado`],
    /// [`EventoChamada::PedidoDeVideo`], [`EventoChamada::QuadroChave`]...).
    pub fn publicar(&self, evento: EventoChamada) {
        if !self.encerrada.load(Ordering::SeqCst) {
            let _ = self.eventos.try_send(evento);
        }
    }

    /// O vídeo da câmera ligada: o teste lê o que ela manda e escreve o vídeo do outro lado.
    /// `None` com a câmera desligada.
    pub fn video(&self) -> Option<CanaisVideo> {
        self.travar_video().clone()
    }

    /// Quantos quadros-chave a alça pediu ao outro lado.
    pub fn pedidos_de_quadro_chave(&self) -> usize {
        self.quadros_chave.load(Ordering::SeqCst)
    }

    fn travar_video(&self) -> MutexGuard<'_, Option<CanaisVideo>> {
        self.video.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn viva(&self) -> Result<(), ErroMotor> {
        if self.encerrada.load(Ordering::SeqCst) {
            return Err(ErroMotor::PedidoInvalido(format!(
                "a chamada {} já acabou",
                self.id
            )));
        }
        Ok(())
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
        self.0.viva()?;
        self.0.mudo.store(mudo, Ordering::SeqCst);
        Ok(())
    }

    async fn desligar(&self) {
        if !self.0.encerrada.load(Ordering::SeqCst) {
            self.0.desligada.store(true, Ordering::SeqCst);
        }
        self.0.encerrar(MotivoFim::Desligou);
    }

    async fn ligar_camera(&self, video: CanaisVideo) -> Result<(), ErroMotor> {
        self.0.viva()?;
        *self.0.travar_video() = Some(video);
        Ok(())
    }

    async fn desligar_camera(&self) -> Result<(), ErroMotor> {
        self.0.viva()?;
        self.0.travar_video().take();
        Ok(())
    }

    fn pedir_quadro_chave(&self) {
        self.0.quadros_chave.fetch_add(1, Ordering::SeqCst);
    }

    fn eventos(&self) -> async_channel::Receiver<EventoChamada> {
        self.0.recebidos.clone()
    }
}
