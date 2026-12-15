//! Histórico de mensagens em SQLite cifrado com SQLCipher (camada 2).
//!
//! Abre o `historico.db` com a chave da conta, aplica as migrações e faz as consultas do serviço,
//! do tray e da CLI.
//!
//! Regras:
//! - a API é síncrona (rusqlite) e o [`Historico`] guarda uma conexão só atrás de uma trava;
//! - o que depende do relógio recebe o instante (`agora`), nunca lê o relógio;
//! - os formatos da API vêm do `zap-api` ([`zap_api::MensagemUI`], [`zap_api::ResumoConversa`]
//!   e os demais), e os contatos são o [`zap_api::Contato`];
//! - o "não achou" é o [`ErroHistorico::NaoEncontrado`].

mod abertura;
mod acoes;
mod agenda;
mod agente;
mod aprovacoes;
mod automacao;
mod chamadas;
mod chave;
mod citacao;
mod consulta;
mod conversao;
mod envios;
mod erro;
mod esquema;
mod estado;
mod gravacao;
mod interacao;
mod interface;
mod json;
mod lid;
mod nativo;

pub use abertura::Historico;
pub use agenda::AgendamentoGravado;
pub use agente::{
    META_AGENTE_ERRO, META_AGENTE_NOME, META_AGENTE_VISTO, ReservaResposta, RespostaAgente,
};
pub use chamadas::{RegistroChamada, SituacaoChamada, TIPO_CHAMADA};
pub use chave::{Chave, ErroChave, TAMANHO_CHAVE};
pub use consulta::Resultado;
pub use conversao::converter_se_em_claro;
pub use erro::ErroHistorico;
pub use estado::Grupo;
pub use gravacao::{Conversa, Mensagem, tipo_do_jid};
pub use interface::ChaveMensagem;
pub use nativo::CONVERSA_STATUS;
