//! Mídia (envio, download, reenvio) e fotos de perfil.

use wacore_binary::Jid;
use waproto::whatsapp as wa;

/// Tipo da mídia a subir; define o contexto de cifra (`MediaType`, `wacore/src/download.rs:133`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TipoMidia {
    /// Imagem.
    Imagem,
    /// Vídeo (inclusive o vídeo redondo).
    Video,
    /// Áudio e mensagem de voz.
    Audio,
    /// Documento.
    Documento,
    /// Figurinha.
    Figurinha,
}

/// Mídia já cifrada e no servidor, pronta para entrar na mensagem (`UploadResponse`,
/// `src/upload.rs:413-425`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MidiaEnviada {
    /// URL no CDN.
    pub url: String,
    /// Caminho direto no CDN.
    pub direct_path: String,
    /// Chave da mídia.
    pub chave: [u8; 32],
    /// SHA-256 do arquivo cifrado.
    pub sha256_cifrado: [u8; 32],
    /// SHA-256 do arquivo em claro.
    pub sha256: [u8; 32],
    /// Tamanho em claro, em bytes.
    pub tamanho: u64,
    /// Quando a chave foi gerada, em segundos Unix.
    pub chave_em: i64,
}

/// Parte baixável de uma mensagem (os `Downloadable` de `wacore/src/download.rs:354-378`).
#[derive(Debug, Clone, PartialEq)]
pub enum MidiaBaixavel {
    /// Imagem.
    Imagem(wa::message::ImageMessage),
    /// Vídeo.
    Video(wa::message::VideoMessage),
    /// Áudio.
    Audio(wa::message::AudioMessage),
    /// Documento.
    Documento(wa::message::DocumentMessage),
    /// Figurinha.
    Figurinha(wa::message::StickerMessage),
    /// A imagem grande da prévia de link (os campos `thumbnail*` do texto).
    ImagemLink(Box<wa::message::ExtendedTextMessage>),
}

/// Tamanho da foto de perfil pedida.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TamanhoFoto {
    /// Miniatura (`preview`).
    Previa,
    /// Imagem inteira (`image`).
    Completa,
}

/// Resposta da consulta de foto que não é erro (`ProfilePictureLookup`,
/// `wacore/src/iq/contacts.rs:84-94`). Sem foto e foto escondida voltam como
/// [`crate::ErroMotor::FotoNaoDefinida`] e [`crate::ErroMotor::FotoSemPermissao`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsultaFoto {
    /// Foto encontrada.
    Encontrada(InfoFoto),
    /// O ID informado ainda é o atual (consulta condicional com o ID da foto já conhecida).
    Inalterada,
}

/// Foto de perfil encontrada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoFoto {
    /// ID da foto no servidor.
    pub id: String,
    /// URL para baixar.
    pub url: String,
    /// Caminho direto, quando o servidor manda.
    pub direct_path: Option<String>,
}

/// De quem é a foto a trocar ou remover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AlvoFoto {
    /// A foto desta conta.
    Propria,
    /// A foto de um grupo.
    Grupo(Jid),
}
