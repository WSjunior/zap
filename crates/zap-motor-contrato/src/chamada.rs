//! Chamadas 1:1 de voz e de vídeo: o que o motor publica sobre elas e a alça de uma chamada em
//! andamento.
//!
//! O vídeo anda já comprimido, em H.264 Annex-B: uma access unit inteira por quadro, com os start
//! codes. Quem captura e quem mostra é a janela; o motor só leva os quadros.
//!
//! O áudio anda em `i16` mono a 16 kHz. O que vai do serviço ao motor (o microfone) segue em quadros
//! de [`AMOSTRAS_POR_QUADRO`]; quadro de outro tamanho o motor descarta. O que sai do motor (o
//! alto-falante) chega em pedaços de [`AMOSTRAS_POR_PEDACO`] a cada 20 ms.

use async_trait::async_trait;
use wacore_binary::Jid;

use crate::erro::ErroMotor;

/// Taxa do áudio das chamadas, nos dois sentidos.
pub const TAXA_AUDIO: u32 = 16_000;
/// Amostras de um quadro do microfone: 60 ms a 16 kHz (`WA_FRAME_SAMPLES` da whatsapp-rust).
pub const AMOSTRAS_POR_QUADRO: usize = 960;
/// Amostras de um pedaço do alto-falante: 20 ms a 16 kHz (`PLAYOUT_DRAIN` do wacore).
pub const AMOSTRAS_POR_PEDACO: usize = 320;
/// Capacidade do canal do alto-falante: 300 ms. Cheio, o motor descarta o pedaço novo.
pub const PEDACOS_NO_ALTO_FALANTE: usize = 15;

/// Uma chamada que começou a tocar nesta conta (`CallAction::Offer` ao vivo).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChamadaRecebida {
    /// ID da chamada (`call_id`), o mesmo de todos os eventos dela.
    pub id: String,
    /// Quem liga, sem aparelho: o telefone (`caller_pn`) quando vier, senão o `call_creator`, que
    /// pode ser `@lid`. Quem resolve o `@lid` é o serviço.
    pub de: Jid,
    /// Chamada de vídeo.
    pub video: bool,
    /// Chamada de grupo.
    pub grupo: bool,
    /// Horário do servidor, em segundos desde a época.
    pub em: i64,
}

/// Como uma chamada terminou.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotivoFim {
    /// Uma das pontas desligou depois de atender.
    Desligou,
    /// Tocou e ninguém atendeu, ou quem ligava desistiu.
    Perdida,
    /// O outro lado recusou a chamada que esta conta fez.
    Recusada,
    /// Outro aparelho desta conta atendeu.
    AtendidaEmOutro,
    /// Outro aparelho desta conta recusou.
    RecusadaEmOutro,
    /// A mídia caiu (relay, rede) ou a montagem falhou.
    Queda,
}

/// O que acontece numa chamada atendida ou feita por esta conta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventoChamada {
    /// O áudio está passando nos dois sentidos (`CallEvent::MediaConnected`).
    Conectada,
    /// O outro lado ligou (`true`) ou desligou a câmera.
    VideoDoOutroLado(bool),
    /// O outro lado pediu para passar a chamada de voz a vídeo; [`AlcaChamada::ligar_camera`]
    /// aceita.
    PedidoDeVideo,
    /// A câmera desta conta precisa mandar um quadro-chave já (o outro lado perdeu quadros).
    QuadroChave,
    /// A chamada acabou; depois deste evento a alça não publica mais nada.
    Encerrada(MotivoFim),
}

/// Os dois lados do áudio de uma chamada, vistos do serviço.
#[derive(Debug, Clone)]
pub struct CanaisAudio {
    /// O que vai para o outro lado, em quadros de [`AMOSTRAS_POR_QUADRO`].
    pub microfone: async_channel::Receiver<Vec<i16>>,
    /// O que chega do outro lado, em pedaços de [`AMOSTRAS_POR_PEDACO`]. Crie com capacidade
    /// [`PEDACOS_NO_ALTO_FALANTE`].
    pub alto_falante: async_channel::Sender<Vec<i16>>,
}

/// Relógio do vídeo das chamadas (90 kHz), o do tempo de captura de cada quadro.
pub const RELOGIO_VIDEO: u32 = 90_000;

/// Um quadro da câmera desta conta, já comprimido.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuadroCamera {
    /// Uma access unit H.264 Annex-B inteira (Constrained Baseline, SPS e PPS repetidos).
    pub dados: Vec<u8>,
    /// Quando foi capturado, no [`RELOGIO_VIDEO`]; volta a zero ao passar de `u32`.
    pub tempo: u32,
}

/// Um quadro do vídeo do outro lado, ainda comprimido.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuadroRecebido {
    /// Uma access unit H.264 Annex-B inteira.
    pub dados: Vec<u8>,
    /// Traz SPS, PPS ou IDR: dá para (re)começar a decodificar por ele.
    pub chave: bool,
    /// Quartos de volta que a imagem precisa girar para ficar em pé (0 a 3).
    pub orientacao: u8,
}

/// Os dois lados do vídeo de uma chamada, vistos do serviço.
#[derive(Debug, Clone)]
pub struct CanaisVideo {
    /// O que vai para o outro lado.
    pub camera: async_channel::Receiver<QuadroCamera>,
    /// Quadros por segundo da câmera, o passo do tempo entre quadros (não pode ser zero).
    pub quadros_por_segundo: u32,
    /// O que chega do outro lado.
    pub tela: async_channel::Sender<QuadroRecebido>,
}

/// Uma chamada atendida ou feita por esta conta.
#[async_trait]
pub trait AlcaChamada: Send + Sync {
    /// ID da chamada.
    fn id(&self) -> &str;

    /// Liga ou desliga o mudo do microfone.
    ///
    /// # Errors
    ///
    /// A chamada já acabou ou o motor não conseguiu mudar o estado.
    async fn mudo(&self, mudo: bool) -> Result<(), ErroMotor>;

    /// Desliga a chamada e avisa o outro lado. Chamada já encerrada não faz nada.
    async fn desligar(&self);

    /// Liga a câmera desta conta: aceita o pedido de vídeo do outro lado, religa a câmera numa
    /// chamada que já é de vídeo ou, numa de voz, pede para passar a vídeo.
    ///
    /// # Errors
    ///
    /// A chamada já acabou ou o motor não conseguiu ligar o vídeo.
    async fn ligar_camera(&self, video: CanaisVideo) -> Result<(), ErroMotor>;

    /// Desliga a câmera desta conta; o vídeo do outro lado continua chegando.
    ///
    /// # Errors
    ///
    /// A chamada já acabou ou o motor não conseguiu desligar o vídeo.
    async fn desligar_camera(&self) -> Result<(), ErroMotor>;

    /// Pede ao outro lado um quadro-chave: o decodificador perdeu um quadro e não consegue
    /// seguir. O motor limita a frequência dos pedidos.
    fn pedir_quadro_chave(&self);

    /// Os eventos da chamada, em ordem; termina com [`EventoChamada::Encerrada`]. Um consumidor só.
    fn eventos(&self) -> async_channel::Receiver<EventoChamada>;
}
