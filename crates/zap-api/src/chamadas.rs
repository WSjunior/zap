//! Ligações de voz: o estado da chamada (evento `chamada` e `GET /status`) e os corpos das rotas
//! `/chamadas/*` do socket.

use serde::{Deserialize, Serialize};

use crate::mensagens::ItemTranscricao;
use crate::omitir;

/// A chamada da conta: a que está em andamento ou a que acabou de acabar (`estado` "encerrada").
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EstadoChamada {
    /// "tocando" (recebida, esperando atender), "chamando" (feita, esperando o outro lado),
    /// "em_chamada" ou "encerrada".
    pub estado: String,
    pub id: String,
    /// A conversa direta com a outra ponta.
    pub com: String,
    /// Esta conta ligou.
    #[serde(skip_serializing_if = "omitir::falso")]
    pub de_mim: bool,
    /// Quando o áudio conectou, em segundos Unix; zero antes disso.
    #[serde(skip_serializing_if = "omitir::zero")]
    pub conectada_em: i64,
    #[serde(skip_serializing_if = "omitir::falso")]
    pub mudo: bool,
}

/// `{id}`: corpo de `POST /chamadas/atender` e `/chamadas/recusar` e resposta de
/// `POST /chamadas/ligar`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoChamada {
    pub id: String,
}

/// `{mudo}`: corpo de `POST /chamadas/mudo`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoMudo {
    pub mudo: bool,
}

/// `{para}`: corpo de `POST /chamadas/ligar`, com o JID da conversa direta.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoLigar {
    pub para: String,
}

/// `{itens}`: resposta de `GET /chamadas/transcricao?id=`, as falas na ordem.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TranscricaoChamada {
    pub itens: Vec<ItemTranscricao>,
}
