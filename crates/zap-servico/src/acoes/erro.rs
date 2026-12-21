//! Falha de uma ação da interface ou de um envio, que o servidor traduz em HTTP.

use std::time::Duration;

use thiserror::Error;

use zap_historico::ErroHistorico;
use zap_motor_contrato::ErroMotor;

use crate::erro::ErroServico;

/// Falha de uma ação. O servidor da 5.4 traduz cada variante num status HTTP; esta enumeração só
/// diz o que aconteceu, sem o status.
///
/// O contrato de envio do `zap-sock` (Tarefa 1.3) depende da separação: só as variantes que
/// provam que nada saiu ([`ErroAcao::Invalido`], [`ErroAcao::Proibido`],
/// [`ErroAcao::NaoEncontrado`], [`ErroAcao::Conflito`] fora das interações e
/// [`ErroAcao::Recusado`]) viram 4xx. Prazo vencido, falha do motor depois de o pedido sair e
/// envio em parte ([`ErroAcao::Motor`], [`ErroAcao::Prazo`], [`ErroAcao::EnvioIncerto`]) viram
/// 5xx, porque a mensagem pode ter saído; a decisão de interação que pode ter saído é
/// [`ErroAcao::InteracaoIncerta`], respondida com 409.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ErroAcao {
    /// O pedido não passou na validação do serviço (texto vazio, JID inválido, temporizador fora
    /// das opções); nada foi pedido ao WhatsApp.
    #[error("{0}")]
    Invalido(String),
    /// A ação não é permitida para esta conta (editar ou apagar mensagem de outra pessoa).
    #[error("{0}")]
    Proibido(String),
    /// A mensagem, o agendamento ou a interação pedida não existe no histórico.
    #[error("{0}")]
    NaoEncontrado(String),
    /// O estado atual impede a ação: limite de fixadas, modo anônimo ligado, interação já
    /// decidida. Nada foi pedido ao WhatsApp.
    #[error("{0}")]
    Conflito(String),
    /// A decisão de uma interação foi enviada sem confirmação: pode ter saído e não pode ser
    /// repetida.
    #[error("{0}")]
    InteracaoIncerta(String),
    /// O WhatsApp não voltou a conectar dentro da espera; nada foi pedido.
    #[error("sem conexão com o WhatsApp após esperar {0:?}")]
    SemConexao(Duration),
    /// O motor recusou o pedido antes de enviar (referência inválida, número sem WhatsApp,
    /// convite inválido ou revogado, foto escondida), ou o WhatsApp recusou a mensagem no `<ack>`.
    #[error(transparent)]
    Recusado(ErroMotor),
    /// Falha do motor ou do servidor do WhatsApp; num envio, a mensagem pode ter saído.
    #[error(transparent)]
    Motor(ErroMotor),
    /// O arquivo não subiu ao CDN (ou passou do prazo de mídia); a mensagem não saiu. O
    /// servidor responde 502, como a [`ErroAcao::Motor`].
    #[error("subindo o arquivo: {0}")]
    Upload(ErroMotor),
    /// O envio passou do prazo do serviço; a mensagem pode ter saído.
    #[error("o envio não terminou em {0:?}; confira a conversa antes de repetir")]
    Prazo(Duration),
    /// Parte do envio saiu, ou não se sabe se saiu: o encaminhamento ou os cartões que falharam
    /// depois do primeiro destino, ou o envio dos agentes que o socket deu como incerto
    /// (`ErroSock::EnvioIncerto` do `zap-sock`). Vira 5xx e não se repete sem conferir.
    #[error("{0}")]
    EnvioIncerto(String),
    /// O histórico falhou.
    #[error(transparent)]
    Servico(#[from] ErroServico),
    /// A pasta ou um arquivo local falhou (o backup da foto de perfil dos agentes); o servidor
    /// responde 500.
    #[error("disco: {0}")]
    Disco(#[from] std::io::Error),
}

impl ErroAcao {
    /// Se a mensagem pode ter saído ([`ErroAcao::Prazo`], [`ErroAcao::Motor`],
    /// [`ErroAcao::InteracaoIncerta`] e [`ErroAcao::EnvioIncerto`]): quem envia de novo sozinho
    /// (a agenda) não repete, porque duplicaria a mensagem.
    #[must_use]
    pub fn pode_ter_saido(&self) -> bool {
        matches!(
            self,
            Self::Prazo(_) | Self::Motor(_) | Self::InteracaoIncerta(_) | Self::EnvioIncerto(_)
        )
    }
}

impl From<ErroMotor> for ErroAcao {
    /// Separa a recusa antes do envio da falha que pode ter deixado a mensagem sair.
    fn from(erro: ErroMotor) -> Self {
        match erro {
            ErroMotor::ReferenciaInvalida(_)
            | ErroMotor::PedidoInvalido(_)
            | ErroMotor::NumeroSemWhatsApp
            | ErroMotor::EnvioRecusado(_)
            | ErroMotor::ConviteInvalido
            | ErroMotor::ConviteRevogado
            | ErroMotor::FotoNaoDefinida
            | ErroMotor::FotoSemPermissao
            | ErroMotor::MidiaVencida
            | ErroMotor::MidiaIndisponivel => Self::Recusado(erro),
            _ => Self::Motor(erro),
        }
    }
}

impl From<ErroHistorico> for ErroAcao {
    fn from(erro: ErroHistorico) -> Self {
        Self::Servico(ErroServico::from(erro))
    }
}

/// A falha de um envio em série (encaminhamento, cartões de contato) depois de `enviadas` de
/// `total` concluídos: antes do primeiro, a falha como veio; depois, [`ErroAcao::EnvioIncerto`],
/// porque parte já saiu e repetir tudo duplicaria.
pub(crate) fn em_parte(erro: ErroAcao, enviadas: usize, total: usize) -> ErroAcao {
    if enviadas == 0 {
        erro
    } else {
        ErroAcao::EnvioIncerto(format!(
            "enviada a {enviadas} de {total}; confira antes de repetir: {erro}"
        ))
    }
}

/// Atalho para [`ErroAcao::Invalido`].
pub(crate) fn invalido(texto: impl Into<String>) -> ErroAcao {
    ErroAcao::Invalido(texto.into())
}
