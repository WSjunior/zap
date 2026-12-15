//! Contatos, privacidade, canais e identidade da conta.

use wacore_binary::Jid;

/// Dados públicos de um usuário (`UserInfo`, `wacore/src/iq/usync.rs:176`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoUsuario {
    /// JID consultado.
    pub jid: Jid,
    /// Telefone, quando informado.
    pub telefone: Option<Jid>,
    /// `@lid`, quando informado.
    pub lid: Option<Jid>,
    /// Recado (o "sobre").
    pub recado: Option<String>,
    /// ID da foto de perfil atual.
    pub foto_id: Option<String>,
}

/// Resposta de "este número tem WhatsApp?" (`IsOnWhatsAppResult`, `wacore/src/iq/usync.rs:154`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultadoNumero {
    /// JID devolvido pelo servidor.
    pub jid: Jid,
    /// Telefone, quando o servidor informa.
    pub telefone: Option<Jid>,
    /// `@lid`, quando o servidor informa.
    pub lid: Option<Jid>,
    /// O número tem conta no WhatsApp.
    pub registrado: bool,
}

/// Categoria de privacidade (`PrivacyCategory`, `wacore/src/iq/privacy.rs:66-93`), com as que a
/// tela de privacidade expõe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CategoriaPrivacidade {
    /// `last`: visto por último.
    VistoPorUltimo,
    /// `online`.
    Online,
    /// `profile`: foto de perfil.
    Foto,
    /// `status`: recado.
    Recado,
    /// `groupadd`: quem pode adicionar em grupos.
    AdicionarEmGrupos,
    /// `readreceipts`: confirmação de leitura.
    ConfirmacaoLeitura,
    /// Outra categoria, com o nome do protocolo.
    Outra(String),
}

/// Valor atual de uma categoria de privacidade (`PrivacySetting`,
/// `wacore/src/iq/privacy.rs:155`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfiguracaoPrivacidade {
    /// Categoria.
    pub categoria: CategoriaPrivacidade,
    /// Valor no protocolo: `all`, `contacts`, `contact_blacklist`, `none`, `match_last_seen`...
    pub valor: String,
}

/// Canal seguido pela conta (`NewsletterMetadata`, `src/features/newsletter.rs:248`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoCanal {
    /// JID do canal.
    pub jid: Jid,
    /// Nome.
    pub nome: String,
}

/// Par `@lid` e telefone conhecido pelo motor (`LidPnEntry`, `wacore/src/types/lid_pn.rs:76`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParLidTelefone {
    /// O `@lid`.
    pub lid: Jid,
    /// O telefone (`@s.whatsapp.net`).
    pub telefone: Jid,
}
