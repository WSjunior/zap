//! Eventos SSE de `GET /eventos` e `GET /api/eventos`: o nome de cada evento (linha
//! `event:`) e o payload (linha `data:`). O transporte (`: conectado`, `: ping`, buffer por
//! assinante) é do servidor e do cliente do socket, não deste crate.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::acoes::Foco;
use crate::chamadas::EstadoChamada;
use crate::comum::SoJid;
use crate::conta::{EstadoPareamento, ModoAnonimo};
use crate::mensagens::MensagemUI;

/// Nomes dos eventos, como vão na linha `event:`.
pub mod nome_evento {
    pub const MENSAGEM: &str = "mensagem";
    pub const CONVERSA: &str = "conversa";
    pub const RECIBO: &str = "recibo";
    pub const PRESENCA: &str = "presenca";
    pub const RECARREGAR: &str = "recarregar";
    pub const ANTIGAS: &str = "antigas";
    pub const AUTOMACAO: &str = "automacao";
    pub const POLITICA: &str = "politica";
    pub const ANONIMO: &str = "anonimo";
    pub const ABRIR: &str = "abrir";
    pub const FOCO: &str = "foco";
    pub const PAREAMENTO: &str = "pareamento";
    pub const CHAMADA: &str = "chamada";
}

/// Evento publicado pelo serviço, com o payload já tipado.
#[derive(Debug, Clone, PartialEq)]
pub enum Evento {
    /// Mensagem nova ou alterada (edição, reação, voto, estado).
    Mensagem(Box<MensagemUI>),
    /// Conversa alterada; `jid` vazio = todas.
    Conversa(SoJid),
    Recibo(EventoRecibo),
    Presenca(EventoPresenca),
    /// Recarregar tudo; payload `{}`.
    Recarregar,
    /// Chegaram mensagens antigas pedidas da conversa.
    Antigas(SoJid),
    /// Automação mudou; payload `null`.
    Automacao,
    /// Política de privacidade mudou; payload `null`.
    Politica,
    Anonimo(ModoAnonimo),
    /// Pedido para a interface abrir a conversa (`POST /abrir`).
    Abrir(SoJid),
    /// Conversa aberta e foco da janela (`POST /api/foco`).
    Foco(Foco),
    /// Andamento da conexão da conta sem sessão (QR code, código, confirmação).
    Pareamento(EstadoPareamento),
    /// A chamada da conta mudou de estado.
    Chamada(EstadoChamada),
}

/// Payload do evento `recibo`: estado novo das mensagens `ids` da conversa.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EventoRecibo {
    pub conversa: String,
    pub ids: Vec<String>,
    pub estado: String,
}

/// Payload do evento `presenca`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EventoPresenca {
    pub jid: String,
    /// Quem digita, em grupo.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub autor: String,
    /// digitando, gravando, parou, online ou offline.
    pub estado: String,
    /// Visto por último em segundos Unix, no `offline`.
    #[serde(skip_serializing_if = "crate::omitir::zero")]
    pub visto: i64,
}

/// Falha ao ler um evento do fluxo.
#[derive(Debug)]
pub enum ErroEvento {
    /// Nome que o serviço não publica.
    Desconhecido(String),
    /// Payload que não corresponde ao evento.
    Payload(serde_json::Error),
}

impl Evento {
    /// Lê o evento a partir do nome (linha `event:`) e do payload (linha `data:`).
    ///
    /// # Errors
    ///
    /// [`ErroEvento::Desconhecido`] quando o nome não é um dos de [`nome_evento`];
    /// [`ErroEvento::Payload`] quando o payload não é o JSON do evento.
    pub fn ler(nome: &str, dados: &str) -> Result<Self, ErroEvento> {
        let evento = match nome {
            nome_evento::MENSAGEM => Self::Mensagem(Box::new(payload(dados)?)),
            nome_evento::CONVERSA => Self::Conversa(payload(dados)?),
            nome_evento::RECIBO => Self::Recibo(payload(dados)?),
            nome_evento::PRESENCA => Self::Presenca(payload(dados)?),
            nome_evento::RECARREGAR => Self::Recarregar,
            nome_evento::ANTIGAS => Self::Antigas(payload(dados)?),
            nome_evento::AUTOMACAO => Self::Automacao,
            nome_evento::POLITICA => Self::Politica,
            nome_evento::ANONIMO => Self::Anonimo(payload(dados)?),
            nome_evento::ABRIR => Self::Abrir(payload(dados)?),
            nome_evento::FOCO => Self::Foco(payload(dados)?),
            nome_evento::PAREAMENTO => Self::Pareamento(payload(dados)?),
            nome_evento::CHAMADA => Self::Chamada(payload(dados)?),
            _ => return Err(ErroEvento::Desconhecido(nome.to_owned())),
        };
        Ok(evento)
    }

    /// Nome do evento, para a linha `event:`.
    pub fn nome(&self) -> &'static str {
        match self {
            Self::Mensagem(_) => nome_evento::MENSAGEM,
            Self::Conversa(_) => nome_evento::CONVERSA,
            Self::Recibo(_) => nome_evento::RECIBO,
            Self::Presenca(_) => nome_evento::PRESENCA,
            Self::Recarregar => nome_evento::RECARREGAR,
            Self::Antigas(_) => nome_evento::ANTIGAS,
            Self::Automacao => nome_evento::AUTOMACAO,
            Self::Politica => nome_evento::POLITICA,
            Self::Anonimo(_) => nome_evento::ANONIMO,
            Self::Abrir(_) => nome_evento::ABRIR,
            Self::Foco(_) => nome_evento::FOCO,
            Self::Pareamento(_) => nome_evento::PAREAMENTO,
            Self::Chamada(_) => nome_evento::CHAMADA,
        }
    }

    /// Payload em JSON, para a linha `data:`.
    ///
    /// # Errors
    ///
    /// Erro do `serde_json` ao serializar o payload; os tipos deste crate não o produzem.
    pub fn dados(&self) -> serde_json::Result<String> {
        match self {
            Self::Mensagem(m) => serde_json::to_string(m),
            Self::Conversa(j) | Self::Antigas(j) | Self::Abrir(j) => serde_json::to_string(j),
            Self::Recibo(r) => serde_json::to_string(r),
            Self::Presenca(p) => serde_json::to_string(p),
            Self::Recarregar => Ok("{}".to_owned()),
            Self::Automacao | Self::Politica => Ok("null".to_owned()),
            Self::Anonimo(a) => serde_json::to_string(a),
            Self::Foco(f) => serde_json::to_string(f),
            Self::Pareamento(p) => serde_json::to_string(p),
            Self::Chamada(c) => serde_json::to_string(c),
        }
    }
}

impl fmt::Display for ErroEvento {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Desconhecido(nome) => write!(f, "evento SSE desconhecido: {nome}"),
            Self::Payload(erro) => write!(f, "payload do evento inválido: {erro}"),
        }
    }
}

impl std::error::Error for ErroEvento {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Desconhecido(_) => None,
            Self::Payload(erro) => Some(erro),
        }
    }
}

fn payload<T: for<'de> Deserialize<'de>>(dados: &str) -> Result<T, ErroEvento> {
    serde_json::from_str(dados).map_err(ErroEvento::Payload)
}
