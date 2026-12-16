//! Mensagens: a `MensagemUI` com citação, reações, mídia e votos, as listas e páginas de
//! mensagens, a busca, os recibos por participante e as interações (listas e botões).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::omitir;

/// Mensagem como a interface mostra: resposta de `GET /api/conversas/{jid}/mensagens`, dos
/// envios e payload do evento `mensagem`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MensagemUI {
    pub seq: i64,
    pub conversa: String,
    pub id: String,
    pub remetente: String,
    pub autor: String,
    pub de_mim: bool,
    /// Segundos Unix.
    pub em: i64,
    pub tipo: String,
    pub texto: String,
    pub estado: String,
    pub editada: bool,
    pub apagada: bool,
    pub favorita: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cita: Option<Citacao>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reacoes: Vec<Reacao>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub midia: Option<Midia>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub votos: Vec<Voto>,
    /// Traduz o `@usuário` do texto para o nome da agenda (só os conhecidos), ordenado pela
    /// chave.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub mencoes: BTreeMap<String, String>,
    /// A mensagem usa o `@todos`.
    #[serde(skip_serializing_if = "omitir::falso")]
    pub menciona_todos: bool,
    /// Foto ou vídeo mandado num álbum: o id da mensagem que junta os itens dele.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub album: String,
    /// A ligação que a linha representa, nas mensagens de `tipo` "chamada".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chamada: Option<ChamadaUI>,
}

/// Uma ligação de voz ou de vídeo, como a linha da conversa mostra.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChamadaUI {
    /// "atendida", "perdida" ou "recusada".
    pub situacao: String,
    /// Segundos de conversa desde o atendimento; zero na chamada que não foi atendida.
    pub duracao: i64,
    /// Há transcrição guardada (só nas ligações de agente).
    #[serde(skip_serializing_if = "omitir::falso")]
    pub transcricao: bool,
    /// Ligação de vídeo.
    #[serde(skip_serializing_if = "omitir::falso")]
    pub video: bool,
}

/// Uma fala da transcrição de uma ligação de agente, como a ponte de agente manda.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemTranscricao {
    /// "pessoa" ou "agente".
    pub quem: String,
    pub texto: String,
    /// Milissegundos desde o início da chamada.
    pub em_ms: i64,
}

/// Mensagem citada.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Citacao {
    pub id: String,
    pub autor: String,
    pub texto: String,
    pub tipo: String,
    pub de_mim: bool,
}

/// Reação a uma mensagem.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reacao {
    pub remetente: String,
    pub emoji: String,
    pub em: i64,
}

/// Voto numa enquete.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Voto {
    pub votante: String,
    /// Nome de quem votou, pela agenda; só na leitura.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub nome: String,
    pub opcoes: Vec<String>,
    pub em: i64,
}

/// Mídia de uma mensagem; todo campo vazio sai do JSON.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Midia {
    /// imagem, video, audio, documento, figurinha, contato, enquete...
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tipo: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mime: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub nome_arquivo: String,
    #[serde(skip_serializing_if = "omitir::zero")]
    pub tamanho: u64,
    /// Segundos.
    #[serde(skip_serializing_if = "omitir::zero")]
    pub duracao: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub forma_onda: Vec<i64>,
    #[serde(skip_serializing_if = "omitir::zero")]
    pub largura: u32,
    #[serde(skip_serializing_if = "omitir::zero")]
    pub altura: u32,
    #[serde(skip_serializing_if = "omitir::zero")]
    pub paginas: u32,
    #[serde(skip_serializing_if = "omitir::falso")]
    pub voz: bool,
    #[serde(skip_serializing_if = "omitir::falso")]
    pub gif: bool,
    #[serde(skip_serializing_if = "omitir::falso")]
    pub redondo: bool,
    #[serde(skip_serializing_if = "omitir::falso")]
    pub animada: bool,
    #[serde(skip_serializing_if = "omitir::falso")]
    pub visualizacao_unica: bool,
    #[serde(skip_serializing_if = "omitir::falso")]
    pub miniatura: bool,
    #[serde(skip_serializing_if = "omitir::falso")]
    pub baixavel: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<PreviaLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enquete: Option<Enquete>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub contatos: Vec<CartaoContato>,
}

/// Prévia de link.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviaLink {
    pub url: String,
    pub titulo: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub descricao: String,
    #[serde(skip_serializing_if = "omitir::falso")]
    pub miniatura: bool,
    /// Tamanho da imagem grande, que se baixa pela rota da mídia; 0 sem ela.
    #[serde(skip_serializing_if = "omitir::zero")]
    pub largura: u32,
    #[serde(skip_serializing_if = "omitir::zero")]
    pub altura: u32,
}

/// Enquete.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Enquete {
    pub pergunta: String,
    pub opcoes: Vec<String>,
    pub multipla: bool,
}

/// Cartão de contato enviado numa mensagem.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CartaoContato {
    pub nome: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub numero: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub telefone: String,
    /// Conta comercial (o vCard traz `X-WA-BIZ-NAME`): o balão oferece "Mostrar empresa".
    #[serde(skip_serializing_if = "omitir::falso")]
    pub empresa: bool,
}

/// `{mensagens}`: mensagens de uma conversa e cartões de contato enviados.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListaMensagens {
    pub mensagens: Vec<MensagemUI>,
}

/// `{mensagens, total}`: favoritas (`GET /api/favoritas`) e mídias de uma conversa
/// (`GET /api/conversas/{jid}/midias`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PaginaMensagens {
    pub mensagens: Vec<MensagemUI>,
    pub total: i64,
}

/// Mensagem achada pela busca.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ResultadoBusca {
    pub conversa: String,
    pub conversa_nome: String,
    pub id: String,
    pub autor: String,
    pub de_mim: bool,
    pub em: i64,
    pub texto: String,
}

/// `GET /api/busca`: `{mensagens}` com os resultados.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListaBusca {
    pub mensagens: Vec<ResultadoBusca>,
}

/// Interação (lista ou botões) de uma mensagem. A rota devolve `null` quando a mensagem não
/// tem interação: leia como `Option<Interacao>`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Interacao {
    pub tipo: String,
    pub opcoes: Vec<OpcaoInteracao>,
    pub fechada: bool,
    pub em: i64,
    /// Id da opção escolhida, quando o serviço guardou a escolha. Sem o campo, o menu fechado
    /// aparece como encerrado.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub escolhida: Option<String>,
}

/// Opção de uma interação.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpcaoInteracao {
    pub id: String,
    pub titulo: String,
}

/// Resposta de `POST .../interacao`: `{estado: "aguardando", mensagem}`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RespostaInteracao {
    pub estado: String,
    pub mensagem: String,
}

/// Recibo de um participante numa mensagem minha de grupo.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recibo {
    pub participante: String,
    pub nome: String,
    /// "entregue", "lida" ou "tocada".
    pub estado: String,
    pub em: i64,
}

/// `GET .../mensagens/{id}/recibos`: `{recibos}`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListaRecibos {
    pub recibos: Vec<Recibo>,
}
