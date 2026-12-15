//! Conta: estado da conexão, modo anônimo, perfil, privacidade, espaço usado, marcação de
//! todas como lidas e a foto de perfil da conta dos agentes.

use serde::{Deserialize, Serialize};

use crate::chamadas::EstadoChamada;

/// `GET /api/estado`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EstadoConexao {
    pub conectado: bool,
    /// JID da conta.
    pub eu: String,
    pub anonimo: bool,
    /// A conta acabou de ser conectada e o celular ainda manda as conversas.
    #[serde(skip_serializing_if = "crate::omitir::falso")]
    pub recebendo: bool,
    /// A conexão em andamento; só existe com a conta sem sessão.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pareamento: Option<EstadoPareamento>,
}

/// A conta sem sessão, à espera do celular: em `GET /api/estado` e no evento `pareamento`. O QR
/// code e o código valem ao mesmo tempo; o primeiro que o celular usar conecta.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EstadoPareamento {
    /// O conteúdo do QR code da vez; vazio enquanto ele não chega.
    pub qr: String,
    /// Os QR codes desta rodada acabaram sem leitura: `POST /api/pareamento/qr` pede outros.
    pub qr_vencido: bool,
    pub codigo: Option<CodigoPareamento>,
    /// O celular aceitou, e a conta está conectando.
    pub confirmado: bool,
    /// A conta estava conectada e foi desconectada pelo celular.
    pub desconectada: bool,
    /// A última falha; vazio sem falha.
    pub erro: String,
}

/// Código para digitar no celular: resposta de `POST /api/pareamento/codigo`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CodigoPareamento {
    pub codigo: String,
    /// O telefone do pedido, só dígitos, com o código do país.
    pub telefone: String,
    /// Até quando vale, em segundos Unix.
    pub valido_ate: i64,
}

/// Corpo de `POST /api/pareamento/codigo`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoTelefone {
    pub telefone: String,
}

/// `GET /status` do socket.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StatusConexao {
    pub conectado: bool,
    /// O que chegou enquanto a conta estava fora já foi gravado, sem voto perdido: dá para
    /// decidir pelas respostas e pelos votos lidos agora.
    pub sincronizado: bool,
    /// O JID de telefone da conta, vazio sem sessão.
    pub jid: String,
    /// O `@lid` da conta, vazio enquanto não se sabe.
    pub lid: String,
    /// A chamada em andamento, quando há.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chamada: Option<EstadoChamada>,
}

/// `{ligado}`: resposta de `GET` e `POST /anonimo` do socket, corpo de `POST /api/anonimo`
/// e payload do evento `anonimo`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModoAnonimo {
    pub ligado: bool,
}

/// Corpo de `POST /anonimo` do socket: sem `ligado`, a rota responde 400 "informe ligado".
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DefinirAnonimo {
    pub ligado: Option<bool>,
}

/// `GET /api/perfil`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Perfil {
    pub jid: String,
    pub nome: String,
    pub recado: String,
    pub foto_id: String,
}

/// `GET /api/privacidade`: valores crus do WhatsApp ("all", "contacts", "contact_blacklist",
/// "none", "match_last_seen"...).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Privacidade {
    pub visto_por_ultimo: String,
    pub online: String,
    pub foto: String,
    pub recado: String,
    pub confirmacao_leitura: String,
    pub grupos: String,
}

/// `GET /api/armazenamento`: bytes usados por pasta e arquivo da conta.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Armazenamento {
    pub midia: i64,
    pub fotos: i64,
    /// `historico.db` mais o `-wal`.
    pub banco: i64,
    pub sessao: i64,
}

/// `POST /api/marcar-todas`: `{n}` conversas marcadas como lidas.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Marcadas {
    pub n: i64,
}

/// `PUT /perfil/foto` do socket dos agentes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FotoPerfilSalva {
    /// ID da foto nova no WhatsApp.
    pub id: String,
    pub verificado: bool,
    /// Caminho da cópia da foto anterior (vazio quando não havia).
    pub backup: String,
}
