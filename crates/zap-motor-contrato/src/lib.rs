//! Contrato entre o serviço e o motor do WhatsApp (camada 0).
//!
//! O serviço (`zap-servico`) fala com o WhatsApp só pela trait [`Motor`]; o `zap-motor`
//! implementa a trait sobre a whatsapp-rust e chama o serviço de volta por duas traits que o
//! serviço implementa: [`GravadorDuravel`], para gravar as mensagens antes do ACK, e
//! [`ReceptorEventos`], para entregar os demais eventos ([`EventoMotor`]).
//!
//! O crate depende só de `waproto` (as mensagens do protocolo), `wacore-binary` (o [`Jid`]),
//! `thiserror` e `async-trait`: nada de runtime, de rede ou da whatsapp-rust. Os tipos do motor
//! que não estão nesses dois crates (`MessageInfo`, `GroupMetadata`, os eventos) ganham aqui um
//! tipo próprio, e o `zap-motor` converte.
//!
//! # Por que `async-trait`
//!
//! As traits [`Motor`] e [`GravadorDuravel`] são usadas como objeto: o serviço guarda um
//! `Arc<dyn Motor>` (o estado do axum fica sem parâmetro de tipo, e o motor falso dos testes
//! entra no mesmo lugar), e o `zap-motor` guarda um `Arc<dyn GravadorDuravel>` dentro do gancho
//! de durabilidade da whatsapp-rust, que também é um objeto. No Rust 1.100, uma trait com
//! `async fn` (ou com `-> impl Future`) não pode virar `dyn` (erro E0038), e escrever à mão
//! `-> Pin<Box<dyn Future + Send + '_>>` em cada um dos mais de 60 métodos é o que o
//! `async-trait` gera. O custo é uma alocação por chamada, desprezível diante da ida à rede; a
//! própria whatsapp-rust usa `async-trait` nos ganchos dela (`InboundDurabilityHook`). O
//! `async-trait` é só macro procedural: não traz runtime para a árvore.
//!
//! Quem implementa as traits usa o atributo reexportado aqui,
//! [`async_trait`](macro@async_trait), e não precisa declarar a dependência.
//!
//! [`Jid`]: wacore_binary::Jid

mod app_state;
mod chamada;
mod conta;
mod erro;
mod eventos;
mod grupo;
mod mensagem;
mod midia;
mod motor;

pub use app_state::{ColecaoAppState, ModoRessincronizacao, RelatorioSincronizacao, Silencio};
pub use async_trait::async_trait;
pub use chamada::{
    AMOSTRAS_POR_PEDACO, AMOSTRAS_POR_QUADRO, AlcaChamada, CanaisAudio, CanaisVideo,
    ChamadaRecebida, EventoChamada, MotivoFim, PEDACOS_NO_ALTO_FALANTE, QuadroCamera,
    QuadroRecebido, RELOGIO_VIDEO, TAXA_AUDIO,
};
pub use conta::{
    CategoriaPrivacidade, ConfiguracaoPrivacidade, InfoCanal, InfoUsuario, ParLidTelefone,
    ResultadoNumero,
};
pub use erro::{ErroGravacao, ErroMotor};
pub use eventos::{
    AcaoGrupo, ConversaApagada, ConversaHistorico, ConversaLimpa, EventoMotor, FotoAlterada,
    InfoMensagem, LoteHistorico, MembroNotificado, MensagemHistorico, MensagemRecebida,
    MudancaConversa, MudancaGrupo, MudancaMensagem, NomeHistorico, OrigemMensagem, PresencaContato,
    PresencaConversa, Recibo, TipoRecibo,
};
pub use grupo::{
    EntradaGrupo, InfoGrupo, MudancaParticipantes, ParticipanteGrupo, ResultadoParticipante,
};
pub use mensagem::{
    EstadoConversa, PedidoEnvio, Presenca, RefEnquete, RefMensagem, ResultadoEnvio, TipoLeitura,
};
pub use midia::{
    AlvoFoto, ConsultaFoto, InfoFoto, MidiaBaixavel, MidiaEnviada, TamanhoFoto, TipoMidia,
};
pub use motor::{GravadorDuravel, Motor, ReceptorEventos};
