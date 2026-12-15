//! Dados e administração de grupos e comunidades.

use wacore_binary::Jid;

/// Dados de um grupo (`GroupMetadata`, `src/features/groups.rs:888`), com o que o serviço grava
/// no histórico e mostra na prévia de convite.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InfoGrupo {
    /// JID do grupo.
    pub jid: Jid,
    /// Nome (assunto).
    pub nome: String,
    /// Descrição.
    pub descricao: Option<String>,
    /// ID da descrição atual.
    pub descricao_id: Option<String>,
    /// Participantes. Pode vir vazio na prévia de convite.
    pub participantes: Vec<ParticipanteGrupo>,
    /// Total de participantes informado pelo servidor, quando vem.
    pub quantidade_participantes: Option<u32>,
    /// Só admins enviam mensagens (`is_announcement`).
    pub so_admins_enviam: bool,
    /// Só admins editam os dados do grupo (`is_locked`).
    pub so_admins_editam: bool,
    /// Entrada precisa de aprovação de admin.
    pub aprovacao_entrada: bool,
    /// Temporizador de mensagens temporárias, em segundos; `None` desligado.
    pub temporizador: Option<u32>,
    /// É uma comunidade (grupo pai, `is_parent_group`).
    pub comunidade: bool,
    /// É o grupo de avisos da comunidade (`is_default_sub_group`).
    pub avisos: bool,
    /// Comunidade a que o grupo pertence (`parent_group_jid`).
    pub comunidade_pai: Option<Jid>,
    /// Quando o grupo foi criado, em segundos Unix.
    pub criado_em: Option<u64>,
}

/// Participante de um grupo (`GroupParticipant`, `src/features/groups.rs:1080`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParticipanteGrupo {
    /// JID no endereçamento do grupo (telefone ou `@lid`).
    pub jid: Jid,
    /// Telefone, quando conhecido.
    pub telefone: Option<Jid>,
    /// `@lid`, quando conhecido.
    pub lid: Option<Jid>,
    /// Admin.
    pub admin: bool,
    /// Criador ou superadmin.
    pub super_admin: bool,
    /// Na criação do grupo, o código com que o servidor recusou adicionar a pessoa (`403`
    /// privacidade, `408` saiu há pouco...); `None` com a pessoa no grupo. Motor:
    /// `CreateGroupResult::participant_errors`.
    pub erro: Option<String>,
}

/// Mudança pedida na lista de participantes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MudancaParticipantes {
    /// Adicionar.
    Adicionar,
    /// Remover.
    Remover,
    /// Tornar admin.
    Promover,
    /// Tirar de admin.
    Rebaixar,
}

/// Resultado da mudança para um participante (`ParticipantChangeResponse`,
/// `wacore/src/iq/groups.rs:2169`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultadoParticipante {
    /// Participante.
    pub jid: Jid,
    /// Telefone, quando o servidor informa.
    pub telefone: Option<Jid>,
    /// Código de erro do servidor para este participante (por exemplo `403` de privacidade);
    /// `None` quando deu certo.
    pub erro: Option<String>,
}

/// Resultado da entrada por link de convite (`JoinGroupResult`, `wacore/src/iq/groups.rs:3494`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntradaGrupo {
    /// Entrou no grupo.
    Entrou(Jid),
    /// O pedido ficou esperando aprovação de um admin.
    Pendente(Jid),
}
