//! Contrato JSON da API do zapPessoal (camada 0).
//!
//! Reúne os DTOs de todas as rotas do socket, os nomes e payloads dos eventos SSE e o corpo
//! de erro. É a fonte dos formatos que o serviço, o cliente GPUI, o tray e os agentes ligados
//! à ponte trocam. Sem I/O.
//!
//! Regras dos formatos:
//! - campo opcional sai do JSON quando tem o valor zero do tipo (`skip_serializing_if`);
//! - todo tipo lê com `#[serde(default)]`: campo ausente fica com o valor zero;
//! - número inteiro é `i64`; horário em segundos Unix é `i64`, e o horário em texto
//!   RFC 3339 fica `String`;
//! - mapa vira `BTreeMap`, serializado na ordem das chaves;
//! - campo que pode faltar mas sempre vai no JSON vira `Option`, que serializa `null`.
//!
//! [`Contato`] (`GET /contatos` do socket) escreve `jid`, `nome` e `numero` em minúsculas e lê
//! também as chaves `JID`, `Nome` e `Numero`.

/// Versão do que os programas de fora usam do zap (esta API, a linha de comando e o pacote do
/// release); sobe quando muda de um jeito que eles precisam conferir. Sai no `zap --version`.
pub const VERSAO_API: u32 = 1;

mod acoes;
mod agenda;
mod agente;
mod automacao;
mod chamadas;
mod comum;
mod conta;
mod conversas;
mod envio;
mod eventos;
mod grupos;
mod mensagens;
mod omitir;

pub use acoes::{
    CorpoApagar, CorpoBloquear, CorpoContatos, CorpoCriarGrupo, CorpoDescricaoGrupo, CorpoEditar,
    CorpoEncaminhar, CorpoEnquete, CorpoEnviarTexto, CorpoInteracao, CorpoMembros, CorpoNomeGrupo,
    CorpoPerfil, CorpoPrivacidade, CorpoReagir, CorpoSilenciar, CorpoSim, CorpoTemporarias,
    CorpoVotar, Foco,
};
pub use agenda::{Agendamento, ListaAgendamentos};
pub use agente::{
    ConfiguracaoAgente, ConfirmacaoMenu, CorpoAprovacao, CorpoAssumir, CorpoConcluir,
    CorpoEnviarAgente, CorpoIniciar, EntradaAgente, EscolhaAprovacao, HistoricoMensagens,
};
pub use automacao::{Automacao, EstadoAgente, EstadoAutomacao, OcorrenciaAgente};
pub use chamadas::{
    AvisoVideo, CorpoAtender, CorpoCamera, CorpoChamada, CorpoLigar, CorpoMudo, EstadoChamada,
    QUADROS_POR_SEGUNDO, TranscricaoChamada, desembrulhar_camera, desembrulhar_recebido,
    embrulhar_camera, embrulhar_recebido,
};
pub use comum::{CorpoConversa, Erro, RespostaOk, SoJid};
pub use conta::{
    Armazenamento, CodigoPareamento, CorpoTelefone, DefinirAnonimo, EstadoConexao,
    EstadoPareamento, FotoPerfilSalva, Marcadas, ModoAnonimo, Perfil, Privacidade, StatusConexao,
};
pub use conversas::{
    Bloqueados, Contato, GruposComunidade, InfoContato, ListaCanais, ListaContatos, ListaConversas,
    ListaStatus, ResumoConversa, StatusContato,
};
pub use envio::{
    ContagemEnvios, MenuAprovacao, OpcaoAprovacao, PedidoEnvio, RespostaEnvio, RespostaEnvioUnico,
    ResumoEnvios,
};
pub use eventos::{ErroEvento, Evento, EventoPresenca, EventoRecibo, nome_evento};
pub use grupos::{
    ConfigGrupo, Entrada, FalhaMembro, Falhas, GrupoCriado, InfoGrupo, LinkConvite,
    ParticipanteGrupo, PreviaConvite,
};
pub use mensagens::{
    CartaoContato, ChamadaUI, Citacao, Enquete, Interacao, ItemTranscricao, ListaBusca,
    ListaMensagens, ListaRecibos, MensagemUI, Midia, OpcaoInteracao, PaginaMensagens, PreviaLink,
    Reacao, Recibo, RespostaInteracao, ResultadoBusca, Voto,
};
