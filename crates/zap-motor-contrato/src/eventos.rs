//! Eventos que o motor entrega ao serviço.
//!
//! Os números de linha sem prefixo são de `wacore/src/types/events.rs` da whatsapp-rust no commit
//! fixado.

use std::sync::Arc;
use std::time::Duration;

use wacore_binary::Jid;
use waproto::whatsapp as wa;

use crate::app_state::RelatorioSincronizacao;
use crate::chamada::{ChamadaRecebida, MotivoFim};
use crate::conta::ParLidTelefone;

/// Um evento do motor, já sem tipos da whatsapp-rust.
///
/// O `zap-motor` converte cada `Event` que interessa ao serviço numa destas variantes e as entrega
/// em ordem a um [`crate::ReceptorEventos`]. Mensagens novas de contatos e grupos **não** passam
/// por aqui: elas chegam pelo [`crate::GravadorDuravel`] antes do ACK (ver
/// [`EventoMotor::Mensagens`]).
///
/// Eventos que o serviço trata e que a whatsapp-rust não emite, com o contorno:
///
/// | Evento | Contorno |
/// | --- | --- |
/// | Lista de bloqueio | O `zap-motor` consulta `blocking().get_blocklist()` ao conectar e publica [`EventoMotor::ListaDeBloqueio`]. |
/// | Nome de exibição de terceiros | Não há evento (`RetiredPushNameUpdate` nunca é emitido, `:1147-1157`): o nome vem em [`InfoMensagem::push_name`] de cada mensagem gravada. |
/// | Entrada desta conta num grupo | Vem em [`EventoMotor::Grupo`], com [`AcaoGrupo::Criado`] ou com o próprio JID em [`AcaoGrupo::Entraram`]. |
/// | Reenvio de mídia pelo celular | Vira a chamada síncrona [`crate::Motor::reenviar_midia`]; o handler da notificação na whatsapp-rust só registra log (`src/handlers/notification/mod.rs:194-199`). |
/// | Fim da sincronização do app state | [`EventoMotor::FimSincronizacaoAppState`], publicado pelo `zap-motor` ao fim de [`crate::Motor::ressincronizar_app_state`]. |
/// | Favoritas no app state | [`EventoMotor::Favoritas`]. |
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum EventoMotor {
    /// Sessão autenticada e pronta (`Event::Connected`, `:1047`). Depois de parear, o motor espera
    /// as coleções críticas do app state antes de publicar este evento (`:1989-2001`). O serviço
    /// então atualiza grupos, canais, contatos e números, unifica os `@lid` e ressincroniza.
    Conectado,
    /// A conexão caiu; o motor reconecta sozinho (`Event::Disconnected`, `:1048`).
    Desconectado,
    /// Aparelho desvinculado no celular ou sessão recusada (`Event::LoggedOut`, `:1058`). O
    /// serviço encerra.
    SessaoEncerrada {
        /// Motivo informado pelo servidor, só para log.
        motivo: String,
    },
    /// Outra conexão assumiu a sessão (`Event::StreamReplaced`, `:1187`). O serviço encerra.
    SessaoSubstituida,
    /// Bloqueio temporário da conta (`Event::TemporaryBan`, `:1191`).
    BanimentoTemporario {
        /// Código do motivo (101 a 106).
        codigo: i32,
        /// Quanto tempo dura.
        duracao: Duration,
    },
    /// Falha ao conectar (`Event::ConnectFailure`, `:1192`).
    FalhaConexao {
        /// Código do servidor (400, 403, 503...).
        codigo: i32,
        /// Mensagem do servidor, quando veio.
        mensagem: Option<String>,
    },
    /// Versão do cliente recusada pelo servidor (`Event::ClientOutdated`, `:1065`).
    ClienteDesatualizado,
    /// Começo da fila offline (`Event::OfflineSyncPreview`, `:1173`). O serviço marca a fila
    /// offline como não concluída.
    PreviaSincronizacaoOffline {
        /// Total de itens na fila.
        total: i32,
        /// Quantas são mensagens.
        mensagens: i32,
    },
    /// A fila offline acabou (`Event::OfflineSyncCompleted`, `:1174`). O serviço marca a fila
    /// offline como concluída.
    SincronizacaoOfflineConcluida {
        /// Itens processados.
        quantidade: i32,
    },
    /// A fila offline parou no meio porque a conexão caiu (`Event::OfflineSyncInterrupted`,
    /// `:1293`). Não é conclusão: o resto chega na próxima conexão, depois de nova prévia.
    SincronizacaoOfflineInterrompida {
        /// Total anunciado.
        total: i32,
        /// Quantos chegaram antes da queda.
        entregues: i32,
    },
    /// Mensagens que **não** passaram pelo gancho de durabilidade (`Event::Messages`, `:1090`, com
    /// `MessageBatch::hook_committed` falso, `:1711-1727`): canais (newsletters, sem cifra) e
    /// mensagens recuperadas por PDO. O serviço grava estas aqui.
    ///
    /// Lotes que o gancho já gravou (`hook_committed` verdadeiro) nunca viram este evento: o
    /// `Event::Messages` que a whatsapp-rust publica depois do gancho, com os mesmos itens
    /// (`src/types/durability_hook.rs:103-111`), é descartado no `zap-motor`.
    Mensagens(Arc<[MensagemRecebida]>),
    /// Recibo de entrega, leitura ou reprodução (`Event::Receipt`, `:1091`).
    Recibo(Recibo),
    /// Digitando ou gravando numa conversa (`Event::ChatPresence`, `:1104`).
    PresencaConversa(PresencaConversa),
    /// Online ou visto por último de um contato (`Event::Presence`, `:1105`).
    PresencaContato(PresencaContato),
    /// Lote de histórico (`Event::HistorySync`, `:1172`), com as mensagens já convertidas como as
    /// do caminho ao vivo (ver [`LoteHistorico`]). O de tipo `ON_DEMAND` responde a
    /// [`crate::Motor::pedir_mensagens_antigas`] e traz o ID do pedido.
    Historico(Box<LoteHistorico>),
    /// Mudança num grupo, uma por ação (`Event::GroupUpdate`, `:1113`). A entrada desta conta num
    /// grupo é [`AcaoGrupo::Criado`] ou o próprio JID em [`AcaoGrupo::Entraram`].
    Grupo(MudancaGrupo),
    /// Foto de contato ou grupo trocada ou removida (`Event::PictureUpdate`, `:1106`).
    FotoAlterada(FotoAlterada),
    /// Conversa arquivada ou desarquivada em outro aparelho (`Event::ArchiveUpdate`, `:1162`).
    Arquivada(MudancaConversa<wa::sync_action_value::ArchiveChatAction>),
    /// Conversa fixada ou solta (`Event::PinUpdate`, `:1160`).
    Fixada(MudancaConversa<wa::sync_action_value::PinAction>),
    /// Conversa silenciada ou não (`Event::MuteUpdate`, `:1161`).
    Silenciada(MudancaConversa<wa::sync_action_value::MuteAction>),
    /// Conversa marcada como lida ou não lida (`Event::MarkChatAsReadUpdate`, `:1164`).
    LidaNaConversa(MudancaConversa<wa::sync_action_value::MarkChatAsReadAction>),
    /// Lista inteira de favoritas (`Event::FavoritesUpdate`, `:1312`).
    Favoritas {
        /// A lista nova, completa, na ordem do celular.
        acao: wa::sync_action_value::FavoritesAction,
        /// `from_full_sync` do motor.
        de_sincronizacao_completa: bool,
    },
    /// Configuração "manter conversas arquivadas" (`Event::UnarchiveChatsSettingUpdate`, `:1326`).
    ConfiguracaoArquivadas {
        /// Verdadeiro quando mensagem nova tira a conversa do arquivo (o inverso do botão do
        /// celular).
        desarquivar_ao_receber: bool,
        /// `from_full_sync` do motor.
        de_sincronizacao_completa: bool,
    },
    /// Estrela posta ou tirada (`Event::StarUpdate`, `:1163`).
    Estrela(MudancaMensagem<wa::sync_action_value::StarAction>),
    /// Mensagem apagada só para mim (`Event::DeleteMessageForMeUpdate`, `:1168`). Leva
    /// `de_sincronizacao_completa` (`from_full_sync`, `src/client/app_state.rs:2971-2982`); com ele
    /// ligado, o serviço não apaga na hora: segue a fila de adiados descrita em
    /// [`crate::ReceptorEventos`].
    ApagadaParaMim(MudancaMensagem<wa::sync_action_value::DeleteMessageForMeAction>),
    /// Conversa limpa em outro aparelho (`Event::ClearChatUpdate`, `:1166`). Leva
    /// `de_sincronizacao_completa`; com ele ligado, o serviço não limpa na hora: segue a fila de
    /// adiados descrita em [`crate::ReceptorEventos`], porque a whatsapp-rust emite eventos na
    /// sincronização inicial, inclusive na que segue o pareamento.
    ConversaLimpa(ConversaLimpa),
    /// Conversa apagada em outro aparelho (`Event::DeleteChatUpdate`, `:1165`). Leva
    /// `de_sincronizacao_completa`; com ele ligado, entra na mesma fila de adiados
    /// ([`crate::ReceptorEventos`]).
    ConversaApagada(ConversaApagada),
    /// Contato salvo ou renomeado na agenda do celular (`Event::ContactUpdate`, `:1114`, vindo do
    /// app state). A whatsapp-rust não guarda contatos (`:1150-1152`): é por este evento que o
    /// serviço mantém a agenda em dia.
    Contato(MudancaConversa<wa::sync_action_value::ContactAction>),
    /// Fim de uma ressincronização do app state pedida por
    /// [`crate::Motor::ressincronizar_app_state`]. A whatsapp-rust não tem evento de fim da
    /// sincronização: o `zap-motor` o publica.
    ///
    /// Origem: o retorno `Ok` de `Client::resync_app_state` (`src/features/app_state_resync.rs:209`).
    /// Quando ele volta, toda mutação da sincronização já foi despachada no barramento de eventos
    /// (`src/features/app_state_resync.rs:59-66`), mas pode ainda estar na fila. Por isso o
    /// `zap-motor` põe esta variante **na mesma fila ordenada** que leva ao
    /// [`crate::ReceptorEventos`] os eventos despachados pelo motor, nunca chamando `receber` direto
    /// da tarefa que pediu a ressincronização: assim ela chega depois de todas as
    /// `Estrela`/`ConversaLimpa`/`ConversaApagada`/`ApagadaParaMim` daquela sincronização.
    /// Quando a ressincronização devolve `Err`, não há esta variante: o retorno da chamada é o
    /// aviso.
    ///
    /// Sucesso é [`RelatorioSincronizacao::completo`]: só então o serviço aplica a fila de adiados
    /// (regra em [`crate::ReceptorEventos`]). Com o relatório incompleto, a fila fica pendente.
    ///
    /// A sincronização automática que segue o pareamento não tem sinal de fim: ela só registra
    /// "Initial App State Sync completed." em log (`src/client/app_state.rs:1763-1765`, chamado de
    /// `src/client/node_io.rs:2544`), e a falha vira [`EventoMotor::SincronizacaoAppStateFalhou`].
    /// Um adiado que chega nela leva o serviço a pedir [`crate::Motor::ressincronizar_app_state`],
    /// que produz este fim.
    FimSincronizacaoAppState(RelatorioSincronizacao),
    /// Uma sincronização do app state deixou coleções sem sincronizar
    /// (`Event::AppStateSyncFailed`, `:1236`). Só para log.
    SincronizacaoAppStateFalhou {
        /// O que ficou para trás.
        relatorio: RelatorioSincronizacao,
        /// Se o motor publicou [`EventoMotor::Conectado`] mesmo assim.
        conectado: bool,
    },
    /// Lista de bloqueados lida ao conectar. Contorno da falta de evento de bloqueio: a
    /// whatsapp-rust não lê o filho `<blocklist>` da notificação `account_sync`
    /// (`src/handlers/notification/device.rs:53-90`), então o `zap-motor` chama
    /// `blocking().get_blocklist()` (`src/features/blocking.rs:97`) a cada conexão.
    ListaDeBloqueio(Vec<Jid>),
    /// QR code para o celular ler, no lugar do anterior (`Event::PairingQrCode`). O motor manda um
    /// a cada rodada, enquanto não há sessão.
    QrPareamento {
        /// O conteúdo do QR code. Leva segredo da sessão: não vai para o log.
        codigo: String,
    },
    /// Os QR codes acabaram sem leitura (`Event::PairingQrCodesExhausted`). Sem código pendente,
    /// o motor se desconecta e não volta sozinho.
    QrPareamentoEsgotado,
    /// O código digitado no celular não concluiu a conexão e não vale mais
    /// (`Event::PairingCodeRefresh`).
    CodigoPareamentoVencido,
    /// Conta aceita no celular, por QR code ou código (`Event::PairSuccess`, `:1049`).
    PareamentoConcluido {
        /// Telefone da conta.
        jid: Jid,
        /// `@lid` da conta.
        lid: Jid,
    },
    /// Pareamento recusado (`Event::PairError`, `:1050`, ou `Event::PairingCodeError`, `:1062`).
    PareamentoFalhou {
        /// Motivo, só para log e para a mensagem do `zap pair`.
        motivo: String,
    },
    /// Uma chamada ao vivo começou a tocar (`Event::IncomingCall` com `CallAction::Offer`). A oferta
    /// que esperou na fila offline chega só como [`EventoMotor::ChamadaEncerrada`].
    ChamadaRecebida(ChamadaRecebida),
    /// Uma chamada recebida acabou sem ser atendida aqui: perdida (`Event::MissedCall`) ou resolvida
    /// em outro aparelho desta conta (`Event::CallEndedElsewhere`). O fim de uma chamada atendida
    /// ou feita por esta conta chega pela [`crate::AlcaChamada`].
    ChamadaEncerrada {
        /// ID da chamada.
        id: String,
        /// Quem ligou, sem aparelho; pode ser `@lid`.
        de: Jid,
        /// Horário do servidor, em segundos desde a época.
        em: i64,
        /// [`MotivoFim::Perdida`], [`MotivoFim::AtendidaEmOutro`] ou [`MotivoFim::RecusadaEmOutro`].
        motivo: MotivoFim,
    },
}

/// Quem mandou e onde (`MessageSource`, `wacore/src/types/message.rs:183`).
///
/// Todos os JIDs chegam sem aparelho (`:5` de `5511…:5@s.whatsapp.net` fora), prontos para
/// gravar, na mensagem ao vivo e na do histórico.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrigemMensagem {
    /// Conversa.
    pub chat: Jid,
    /// Autor.
    pub remetente: Jid,
    /// Enviada por esta conta (de outro aparelho ou deste).
    pub de_mim: bool,
    /// A conversa é um grupo.
    pub grupo: bool,
    /// O outro endereço do autor (telefone se `remetente` é `@lid`, e vice-versa).
    pub remetente_alt: Option<Jid>,
    /// O outro endereço do destinatário, nas mensagens desta conta numa conversa direta.
    pub destinatario_alt: Option<Jid>,
}

/// Metadados de uma mensagem recebida (`MessageInfo`, `wacore/src/types/message.rs:441`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InfoMensagem {
    /// Origem.
    pub origem: OrigemMensagem,
    /// ID da mensagem.
    pub id: String,
    /// Nome de exibição do autor (`notify`).
    ///
    /// É o contorno do nome de exibição de terceiros: a whatsapp-rust não emite evento de nome
    /// (`RetiredPushNameUpdate` nunca sai, `wacore/src/types/events.rs:1147-1157`), e o serviço
    /// grava o nome do contato a cada mensagem recebida.
    pub push_name: String,
    /// Quando foi enviada, em segundos Unix.
    pub em: i64,
    /// Chegou pela fila offline.
    pub offline: bool,
    /// O conteúdo veio de dentro de um `editedMessage`, ao vivo ou no histórico. É a única marca
    /// do desembrulho que o serviço lê: ele a usa como trava na 5.1 e na 5.5, para não tratar uma
    /// edição como mensagem nova.
    pub editada: bool,
}

/// Uma mensagem recebida e decifrada (`InboundMessage`, `wacore/src/types/events.rs:1619`).
#[derive(Debug, Clone, PartialEq)]
pub struct MensagemRecebida {
    /// O conteúdo, compartilhado com o motor (sem cópia).
    pub mensagem: Arc<wa::Message>,
    /// Metadados.
    pub info: InfoMensagem,
    /// Temporizador da conversa em segundos, quando a mensagem é temporária.
    pub expiracao_efemera: Option<u32>,
}

/// Recibo recebido (`Receipt`, `wacore/src/types/events.rs:2656`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recibo {
    /// Quem mandou o recibo e em que conversa.
    pub origem: OrigemMensagem,
    /// Mensagens a que o recibo se refere.
    pub ids: Vec<String>,
    /// Quando, em segundos Unix.
    pub em: i64,
    /// Tipo.
    pub tipo: TipoRecibo,
}

/// Tipo de recibo (`ReceiptType`, `wacore/src/types/presence.rs:31-60`), com os que o serviço
/// usa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TipoRecibo {
    /// Entregue.
    Entregue,
    /// Lida pelo destinatário.
    Lida,
    /// Lida por esta conta em outro aparelho (`read-self`).
    LidaPorMim,
    /// Ouvida ou vista pelo destinatário.
    Tocada,
    /// Ouvida ou vista por esta conta em outro aparelho (`played-self`).
    TocadaPorMim,
    /// Qualquer outro (retry, sender, inactive...), que o serviço ignora.
    Outro,
}

/// Atividade numa conversa (`ChatPresenceUpdate`, `wacore/src/types/events.rs:2709`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresencaConversa {
    /// Quem e onde.
    pub origem: OrigemMensagem,
    /// O que está fazendo.
    pub estado: crate::mensagem::EstadoConversa,
}

/// Presença global de um contato (`PresenceUpdate`, `wacore/src/types/events.rs:2716`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresencaContato {
    /// Contato.
    pub jid: Jid,
    /// Online agora.
    pub online: bool,
    /// Visto por último, em segundos Unix, quando informado.
    pub visto_em: Option<i64>,
}

/// Lote de histórico, com o que o serviço lê do `HistorySync`.
///
/// O `zap-motor` decodifica o protobuf (`LazyHistorySync::get`, `wacore/src/types/events.rs:158`)
/// e converte cada `WebMessageInfo` numa [`MensagemRecebida`], com esta derivação:
///
/// - `chat`: o `id` da [`ConversaHistorico`] (o JID da conversa, não o `key.remoteJid`);
/// - `id`: `key.id`; `de_mim`: `key.fromMe`; `grupo`: `chat` é `@g.us`;
/// - `push_name`: `pushName`; `em`: `messageTimestamp`, em segundos;
/// - `remetente`, na ordem:
///   1. de mim: `originalSelfAuthorUserJidString` quando vem; senão o `@lid` da conta se `chat`
///      é `@lid`, e o telefone da conta nos demais (sempre sem aparelho);
///   2. `chat` de pessoa, `@lid`, canal ou bot: o próprio `chat`;
///   3. senão `participant` da `WebMessageInfo`, senão `key.participant`;
///   4. sem nenhum deles a mensagem é descartada com log, e o lote segue.
/// - `remetente_alt` e `destinatario_alt`: `None`. O serviço resolve `@lid` e telefone pelo mapa
///   do próprio lote ([`LoteHistorico::pares_lid`]), que ele grava antes das mensagens.
/// - o conteúdo passa pelo mesmo desembrulho que o `zap-motor` aplica no ao vivo (efêmera,
///   visualização única, `deviceSentMessage`);
/// - edição (`ProtocolMessage` do tipo `MESSAGE_EDIT`): o `id` passa a ser o da mensagem editada
///   (`protocolMessage.key.id`) e o conteúdo, o `editedMessage`.
///
/// Com essa derivação, a chave de idempotência do histórico sai igual à do caminho ao vivo: o
/// serviço grava por (conversa, ID), com a conversa direta unificada no telefone. O remetente não
/// entra na chave, porque o ao vivo e o histórico podem trazer o mesmo autor por `@lid` num e por
/// telefone no outro.
///
/// Fica de fora o que o serviço não lê: `archived` e os demais campos da conversa (o estado da
/// conversa vem do app state), e o resto do `HistorySync`. O `unreadCount` entra: numa conta
/// recém-conectada é ele que diz o que o celular já leu.
#[derive(Debug, Clone, PartialEq)]
pub struct LoteHistorico {
    /// Tipo do lote (`syncType`). O serviço avisa a janela nos `ON_DEMAND`.
    pub tipo: wa::history_sync::HistorySyncType,
    /// ID do pedido, nos lotes `ON_DEMAND` (`peer_data_request_session_id`).
    pub id_pedido: Option<String>,
    /// Conversas do lote, com as mensagens.
    pub conversas: Vec<ConversaHistorico>,
    /// Nomes de exibição de contatos (`pushnames`): o serviço grava cada um como contato.
    pub nomes: Vec<NomeHistorico>,
    /// Pares `@lid` e telefone do lote: `phoneNumberToLidMappings` mais o `lidJid` (ou o `id`) e o
    /// `pnJid` de cada conversa, só os pares de `@lid` com telefone.
    pub pares_lid: Vec<ParLidTelefone>,
}

/// Uma conversa de um lote de histórico (`Conversation` do `HistorySync`).
#[derive(Debug, Clone, PartialEq)]
pub struct ConversaHistorico {
    /// A conversa (`id`).
    pub jid: Jid,
    /// Nome do grupo (`name`). O serviço usa o primeiro não vazio entre este e `nome_exibicao`,
    /// só nos grupos.
    pub nome: Option<String>,
    /// Nome de exibição (`displayName`).
    pub nome_exibicao: Option<String>,
    /// Mensagens recebidas ainda não lidas no celular (`unreadCount`), contadas das mais recentes.
    pub nao_lidas: Option<u32>,
    /// Mensagens convertidas, na ordem do lote.
    pub mensagens: Vec<MensagemHistorico>,
}

/// Uma mensagem de histórico (`HistorySyncMsg.message`), com os dois dados da `WebMessageInfo`
/// que o serviço usa além da mensagem.
#[derive(Debug, Clone, PartialEq)]
pub struct MensagemHistorico {
    /// A mensagem, derivada como em [`LoteHistorico`].
    pub mensagem: MensagemRecebida,
    /// Estrela posta no celular (`starred`).
    pub estrelada: bool,
    /// Votos já recebidos, quando a mensagem é enquete (`pollUpdates`); o serviço os grava junto
    /// da enquete.
    pub votos: Vec<wa::PollUpdate>,
}

/// Nome de exibição de um contato num lote de histórico (`Pushname`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NomeHistorico {
    /// Contato.
    pub jid: Jid,
    /// Nome.
    pub nome: String,
}

/// Uma ação numa notificação de grupo (`GroupUpdate`, `wacore/src/types/events.rs:2810`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MudancaGrupo {
    /// Grupo.
    pub grupo: Jid,
    /// Quem fez a mudança, quando informado.
    pub autor: Option<Jid>,
    /// Quando, em segundos Unix.
    pub em: i64,
    /// O que mudou.
    pub acao: AcaoGrupo,
}

/// Ação de grupo (`GroupNotificationAction`, `wacore/src/stanza/groups.rs:196-345`), com as que o
/// serviço usa e um resto genérico.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcaoGrupo {
    /// Grupo criado com esta conta dentro (`create`). É uma das formas de a conta entrar num
    /// grupo: o serviço busca o grupo inteiro com [`crate::Motor::buscar_grupo`].
    Criado,
    /// Participantes adicionados ou que entraram (`add`, `invite`). Quando a lista traz o próprio
    /// JID, esta conta entrou no grupo.
    Entraram(Vec<MembroNotificado>),
    /// Participantes removidos ou que saíram (`remove`). Com o próprio JID, a conta saiu do grupo.
    Sairam(Vec<MembroNotificado>),
    /// Viraram admin (`promote`).
    Promovidos(Vec<MembroNotificado>),
    /// Deixaram de ser admin (`demote`).
    Rebaixados(Vec<MembroNotificado>),
    /// Nome novo (`subject`).
    Nome(String),
    /// Descrição nova; `None` apagada (`description`).
    Descricao(Option<String>),
    /// Só admins enviam (`announcement` e `not_announcement`).
    SoAdminsEnviam(bool),
    /// Só admins editam (`locked` e `unlocked`).
    SoAdminsEditam(bool),
    /// Temporizador em segundos; 0 desligado (`ephemeral` e `not_ephemeral`).
    Temporizador(u32),
    /// Aprovação de entrada ligada ou desligada (`membership_approval_mode`).
    AprovacaoEntrada(bool),
    /// Outra ação, com o nome do protocolo; o serviço só busca o grupo de novo.
    Outra(String),
}

/// Participante citado numa notificação de grupo (`GroupParticipantInfo`,
/// `wacore/src/stanza/groups.rs:150`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MembroNotificado {
    /// JID no endereçamento do grupo.
    pub jid: Jid,
    /// Telefone, quando informado.
    pub telefone: Option<Jid>,
}

/// Foto trocada (`PictureUpdate`, `wacore/src/types/events.rs:2726`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FotoAlterada {
    /// Contato ou grupo.
    pub jid: Jid,
    /// Quem trocou, nos grupos.
    pub autor: Option<Jid>,
    /// A foto foi removida.
    pub removida: bool,
    /// ID da foto nova.
    pub id: Option<String>,
}

/// Mutação do app state sobre uma conversa ou contato (`ArchiveUpdate`, `PinUpdate`,
/// `MuteUpdate`, `MarkChatAsReadUpdate` e `ContactUpdate`, `wacore/src/types/events.rs:2855-2958`).
#[derive(Debug, Clone, PartialEq)]
pub struct MudancaConversa<A> {
    /// Conversa ou contato.
    pub jid: Jid,
    /// Horário que a própria mutação trazia, em segundos Unix (`action_timestamp`); `None` quando
    /// não veio.
    pub em: Option<i64>,
    /// A ação, como o protobuf a traz.
    pub acao: A,
    /// Veio de uma sincronização completa, que repete ações antigas (`from_full_sync`).
    pub de_sincronizacao_completa: bool,
}

/// Mutação do app state sobre uma mensagem (`StarUpdate` e `DeleteMessageForMeUpdate`,
/// `wacore/src/types/events.rs:2926` e `:3017`).
#[derive(Debug, Clone, PartialEq)]
pub struct MudancaMensagem<A> {
    /// Conversa.
    pub chat: Jid,
    /// Autor da mensagem, nas mensagens alheias em grupo.
    pub participante: Option<Jid>,
    /// ID da mensagem.
    pub id: String,
    /// A mensagem é desta conta.
    pub de_mim: bool,
    /// Horário da mutação, em segundos Unix, quando veio.
    pub em: Option<i64>,
    /// A ação.
    pub acao: A,
    /// Veio de uma sincronização completa (`from_full_sync`).
    pub de_sincronizacao_completa: bool,
}

/// Conversa limpa (`ClearChatUpdate`, `wacore/src/types/events.rs:2979`).
#[derive(Debug, Clone, PartialEq)]
pub struct ConversaLimpa {
    /// Conversa.
    pub jid: Jid,
    /// Apagar também as mensagens com estrela.
    pub apagar_estreladas: bool,
    /// Apagar também a mídia baixada.
    pub apagar_midia: bool,
    /// Horário da mutação, em segundos Unix, quando veio.
    pub em: Option<i64>,
    /// A ação, com o intervalo de mensagens (`message_range`).
    pub acao: wa::sync_action_value::ClearChatAction,
    /// Veio de uma sincronização completa (`from_full_sync`).
    pub de_sincronizacao_completa: bool,
}

/// Conversa apagada (`DeleteChatUpdate`, `wacore/src/types/events.rs:2959`).
#[derive(Debug, Clone, PartialEq)]
pub struct ConversaApagada {
    /// Conversa.
    pub jid: Jid,
    /// Apagar também a mídia baixada.
    pub apagar_midia: bool,
    /// Horário da mutação, em segundos Unix, quando veio.
    pub em: Option<i64>,
    /// A ação, com o intervalo de mensagens (`message_range`).
    pub acao: wa::sync_action_value::DeleteChatAction,
    /// Veio de uma sincronização completa (`from_full_sync`).
    pub de_sincronizacao_completa: bool,
}
