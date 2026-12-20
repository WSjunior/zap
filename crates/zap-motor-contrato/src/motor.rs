//! A trait `Motor` e os dois pontos em que o motor chama o serviço: a gravação durável das
//! mensagens e a entrega dos eventos.
//!
//! Na documentação de cada método, a fachada da whatsapp-rust que o `zap-motor` chama, com o
//! arquivo e a linha no commit fixado.

use std::path::Path;
use std::time::Duration;

use async_trait::async_trait;
use wacore_binary::Jid;
use waproto::whatsapp as wa;

use crate::app_state::{ColecaoAppState, ModoRessincronizacao, RelatorioSincronizacao, Silencio};
use crate::chamada::{AlcaChamada, CanaisAudio, CanaisVideo};
use crate::conta::{
    CategoriaPrivacidade, ConfiguracaoPrivacidade, InfoCanal, InfoUsuario, ParLidTelefone,
    ResultadoNumero,
};
use crate::erro::{ErroGravacao, ErroMotor};
use crate::eventos::{EventoMotor, MensagemRecebida};
use crate::grupo::{EntradaGrupo, InfoGrupo, MudancaParticipantes, ResultadoParticipante};
use crate::mensagem::{
    EstadoConversa, PedidoEnvio, Presenca, RefEnquete, RefMensagem, ResultadoEnvio, TipoLeitura,
};
use crate::midia::{AlvoFoto, ConsultaFoto, MidiaBaixavel, MidiaEnviada, TamanhoFoto, TipoMidia};

/// O cliente do WhatsApp visto pelo serviço.
///
/// O `zap-motor` implementa a trait sobre a whatsapp-rust; os testes do serviço usam um motor
/// falso. Todos os métodos que vão à rede devolvem [`ErroMotor`]; sem conexão, o erro é
/// [`ErroMotor::Desconectado`] e quem espera a reconexão é o serviço, com
/// [`Motor::esperar_conexao`].
#[async_trait]
pub trait Motor: Send + Sync {
    // Identidade e conexão.

    /// Gera um ID de mensagem novo, para enviar com ID escolhido.
    /// Motor: `Client::generate_message_id` (`src/request.rs:374`).
    fn gerar_id_mensagem(&self) -> String;

    /// Se a sessão está autenticada e pronta para pedidos.
    /// Motor: `Client::is_session_ready` (`src/client/lifecycle.rs:2875`).
    fn conectado(&self) -> bool;

    /// Espera a sessão ficar pronta, até o prazo; devolve se ficou.
    /// Motor: `Client::wait_for_session_ready` (`src/client/lifecycle.rs:2855`).
    async fn esperar_conexao(&self, prazo: Duration) -> bool;

    /// Telefone da conta (sem aparelho), ou `None` antes de parear.
    /// Motor: `Client::pn` (`src/client/accessors.rs:788`).
    fn eu(&self) -> Option<Jid>;

    /// `@lid` da conta, ou `None` antes de parear.
    /// Motor: `Client::lid` (`src/client/accessors.rs:793`).
    fn meu_lid(&self) -> Option<Jid>;

    /// Nome de exibição (push name) da conta.
    /// Motor: `Client::push_name` (`src/client/accessors.rs:780`).
    fn nome_proprio(&self) -> String;

    /// Pede o código de pareamento para o telefone (só dígitos, com DDI). O motor se apresenta
    /// como Chrome no Linux, com o nome "zapPessoal". O resultado chega como
    /// [`EventoMotor::PareamentoConcluido`] ou [`EventoMotor::PareamentoFalhou`].
    /// Motor: `Client::pair_with_code` (`src/pair_code.rs:233`).
    ///
    /// # Errors
    ///
    /// Telefone inválido, conta já pareada ou recusa do servidor.
    async fn parear_por_codigo(&self, telefone: &str) -> Result<String, ErroMotor>;

    /// Tira este aparelho dos aparelhos conectados do número (logout no WhatsApp) e encerra o
    /// motor, que não volta a conectar; a sessão gravada, o histórico e a chave ficam. Sem conexão,
    /// não pede nada e o motor continua.
    /// Motor: `Client::logout` (`src/client/lifecycle.rs:2009`).
    ///
    /// # Errors
    ///
    /// [`ErroMotor::Desconectado`] sem conexão para pedir, e a recusa do servidor ao logout
    /// (depois dela o motor também está encerrado).
    async fn sair(&self) -> Result<(), ErroMotor>;

    // Envio.

    /// Envia uma mensagem, com o ID e a expiração do pedido.
    /// Motor: destino de ponta a ponta (contato e grupo) por
    /// `Client::send_creation_message_with_options` (função da cópia em `vendor/whatsapp-rust`,
    /// que devolve a identidade que assinou); só canal, lista de transmissão e status por
    /// `Client::send`. Os dois com `SendOptions::with_message_id` e `ephemeral_expiration`, e a
    /// ListMessage com o nó `<biz>` nos `extra_stanza_nodes`.
    ///
    /// # Errors
    ///
    /// Sem conexão, destino inválido ou recusa do servidor.
    async fn enviar(&self, pedido: PedidoEnvio) -> Result<ResultadoEnvio, ErroMotor>;

    /// Edita uma mensagem desta conta.
    /// Motor: `Client::edit_message` com `EditRequest` (`src/client/messaging.rs:232`), que confere
    /// que a mensagem é desta conta antes de montar a edição.
    ///
    /// # Errors
    ///
    /// Mensagem alheia, fora da janela de edição, sem conexão.
    async fn editar(
        &self,
        alvo: &RefMensagem,
        nova: wa::Message,
    ) -> Result<ResultadoEnvio, ErroMotor>;

    /// Apaga uma mensagem para todos: a própria como remetente, a alheia como admin do grupo.
    /// Motor: `Client::revoke_message` (`src/send/actions.rs:30`), que escolhe `RevokeType::Sender`
    /// ou `RevokeType::Admin` pela referência.
    ///
    /// # Errors
    ///
    /// Sem permissão de admin, sem conexão.
    async fn revogar(&self, alvo: &RefMensagem) -> Result<ResultadoEnvio, ErroMotor>;

    /// Monta a mensagem de criação de enquete, com o segredo novo, sem enviar; o serviço a envia
    /// com [`Motor::enviar`] e o ID que escolher. O `polls().create` da whatsapp-rust cria e já
    /// envia (`src/features/polls.rs:76`), então o `zap-motor` monta a `PollCreationMessage` à mão
    /// com `generate_message_secret` (`wacore/src/reporting_token.rs:349`).
    ///
    /// # Errors
    ///
    /// Menos de 2 ou mais de 12 opções, ou escolhas fora do intervalo.
    fn montar_enquete(
        &self,
        pergunta: &str,
        opcoes: &[String],
        escolhas: u32,
    ) -> Result<wa::Message, ErroMotor>;

    /// Vota numa enquete (substitui o voto anterior) e envia o voto.
    /// Motor: `polls().vote` (`src/features/polls.rs:131`).
    ///
    /// # Errors
    ///
    /// Opção que não existe, sem conexão.
    async fn votar_enquete(
        &self,
        enquete: &RefEnquete,
        opcoes: &[String],
    ) -> Result<ResultadoEnvio, ErroMotor>;

    /// Decifra um voto recebido e devolve os hashes SHA-256 das opções escolhidas.
    /// Motor: `polls().decrypt_vote` (`src/features/polls.rs:249`).
    ///
    /// # Errors
    ///
    /// Segredo errado ou voto corrompido.
    async fn decifrar_voto(
        &self,
        voto: &wa::message::PollUpdateMessage,
        enquete: &RefEnquete,
        eleitor: &Jid,
    ) -> Result<Vec<Vec<u8>>, ErroMotor>;

    /// Hash de uma opção de enquete, como os votos a referenciam.
    /// Motor: `wacore::poll::compute_option_hash` (`wacore/src/poll.rs:53`).
    fn hash_opcao_enquete(&self, opcao: &str) -> [u8; 32];

    // App state: ações sobre conversas e mensagens.

    /// Arquiva ou desarquiva a conversa, até a mensagem do intervalo.
    /// Motor: `chat_actions().archive_chat` e `unarchive_chat`
    /// (`src/features/chat_actions.rs:630` e `:639`).
    ///
    /// # Errors
    ///
    /// Sem conexão ou recusa do servidor.
    async fn arquivar_conversa(
        &self,
        chat: &Jid,
        arquivar: bool,
        intervalo: Option<wa::sync_action_value::SyncActionMessageRange>,
    ) -> Result<(), ErroMotor>;

    /// Fixa ou solta a conversa.
    /// Motor: `chat_actions().pin_chat` e `unpin_chat` (`src/features/chat_actions.rs:648` e
    /// `:653`).
    ///
    /// # Errors
    ///
    /// Sem conexão ou recusa do servidor.
    async fn fixar_conversa(&self, chat: &Jid, fixar: bool) -> Result<(), ErroMotor>;

    /// Silencia a conversa ou tira o silêncio.
    /// Motor: `chat_actions().mute_chat`, `mute_chat_until` e `unmute_chat`
    /// (`src/features/chat_actions.rs:658`, `:664` e `:688`).
    ///
    /// # Errors
    ///
    /// Prazo no passado, sem conexão ou recusa do servidor.
    async fn silenciar_conversa(&self, chat: &Jid, silencio: Silencio) -> Result<(), ErroMotor>;

    /// Marca a conversa como lida ou não lida, até a mensagem do intervalo.
    /// Motor: `chat_actions().mark_chat_as_read` (`src/features/chat_actions.rs:716`).
    ///
    /// # Errors
    ///
    /// Sem conexão ou recusa do servidor.
    async fn marcar_conversa_lida(
        &self,
        chat: &Jid,
        lida: bool,
        intervalo: Option<wa::sync_action_value::SyncActionMessageRange>,
    ) -> Result<(), ErroMotor>;

    /// Põe ou tira a estrela da mensagem.
    /// Motor: `chat_actions().star_message` e `unstar_message`
    /// (`src/features/chat_actions.rs:706` e `:711`).
    ///
    /// # Errors
    ///
    /// Sem conexão ou recusa do servidor.
    async fn marcar_estrela(&self, alvo: &RefMensagem, estrela: bool) -> Result<(), ErroMotor>;

    /// Apaga a conversa.
    /// Motor: `chat_actions().delete_chat` (`src/features/chat_actions.rs:744`).
    ///
    /// # Errors
    ///
    /// Sem conexão ou recusa do servidor.
    async fn apagar_conversa(
        &self,
        chat: &Jid,
        apagar_midia: bool,
        intervalo: Option<wa::sync_action_value::SyncActionMessageRange>,
    ) -> Result<(), ErroMotor>;

    /// Limpa as mensagens da conversa, mantendo a conversa.
    /// Motor: `chat_actions().clear_chat` (`src/features/chat_actions.rs:774`).
    ///
    /// # Errors
    ///
    /// Sem conexão ou recusa do servidor.
    async fn limpar_conversa(
        &self,
        chat: &Jid,
        apagar_estreladas: bool,
        apagar_midia: bool,
        intervalo: Option<wa::sync_action_value::SyncActionMessageRange>,
    ) -> Result<(), ErroMotor>;

    /// Apaga a mensagem só para esta conta; `em` é o horário da mensagem, em segundos Unix.
    /// Motor: `chat_actions().delete_message_for_me` (`src/features/chat_actions.rs:862`).
    ///
    /// # Errors
    ///
    /// Sem conexão ou recusa do servidor.
    async fn apagar_mensagem_para_mim(
        &self,
        alvo: &RefMensagem,
        apagar_midia: bool,
        em: Option<i64>,
    ) -> Result<(), ErroMotor>;

    /// Troca o nome de exibição da conta.
    /// Motor: `profile().set_push_name` (`src/features/profile.rs:222`).
    ///
    /// # Errors
    ///
    /// Nome vazio, sem conexão.
    async fn definir_nome(&self, nome: &str) -> Result<(), ErroMotor>;

    /// Liga ou desliga "manter conversas arquivadas".
    /// Motor: `app_state_settings().set_keep_chats_archived`
    /// (`src/features/app_state_settings.rs:151`).
    ///
    /// # Errors
    ///
    /// Sem conexão ou recusa do servidor.
    async fn manter_arquivadas(&self, manter: bool) -> Result<(), ErroMotor>;

    /// Troca a lista inteira de favoritas.
    /// Motor: `Client::send_app_state_action` (`src/features/chat_actions.rs:1226`) com o
    /// esquema `FAVORITES` (`wacore/appstate/src/schemas.rs:827`).
    ///
    /// # Errors
    ///
    /// Sem conexão ou recusa do servidor.
    async fn definir_favoritas(&self, conversas: &[Jid]) -> Result<(), ErroMotor>;

    /// Ressincroniza coleções do app state. Com `Ok`, o `zap-motor` põe
    /// [`EventoMotor::FimSincronizacaoAppState`] com o mesmo relatório na fila ordenada dos eventos,
    /// depois de todos os eventos que a sincronização gerou; com `Err`, não há esse evento. A fila
    /// de adiados que depende dele está em [`ReceptorEventos`].
    /// Motor: `Client::resync_app_state` (`src/features/app_state_resync.rs:209`).
    ///
    /// O motor espera a conexão sem prazo antes de pedir; o serviço embrulha a chamada com o prazo
    /// dele (`tokio::time::timeout`).
    ///
    /// # Errors
    ///
    /// O pedido não chegou ao servidor (sem conexão, coleção inválida). Recusa de uma coleção não
    /// é erro: fica no relatório. Com erro, a fila de adiados do serviço fica pendente para a
    /// próxima ressincronização.
    async fn ressincronizar_app_state(
        &self,
        colecoes: &[ColecaoAppState],
        modo: ModoRessincronizacao,
    ) -> Result<RelatorioSincronizacao, ErroMotor>;

    // Recibos e presença.

    /// Manda o recibo de leitura ou reprodução das mensagens de um remetente.
    /// Motor: `Client::mark_as_read_with_visibility` e `mark_as_played_with_visibility`
    /// (`src/receipt.rs:1378` e `:1459`), com `ReceiptVisibility::SelfOnly` nas variantes "só
    /// para mim".
    ///
    /// # Errors
    ///
    /// Sem conexão.
    async fn marcar_lidas(
        &self,
        chat: &Jid,
        remetente: Option<&Jid>,
        ids: &[String],
        tipo: TipoLeitura,
    ) -> Result<(), ErroMotor>;

    /// Avisa que esta conta está digitando, gravando ou parou.
    /// Motor: `chatstate().send` (`src/features/chatstate.rs:37`).
    ///
    /// # Errors
    ///
    /// Sem conexão.
    async fn enviar_estado_conversa(
        &self,
        chat: &Jid,
        estado: EstadoConversa,
    ) -> Result<(), ErroMotor>;

    /// Fica online ou offline. O `zap-motor` liga a política manual de presença
    /// (`Client::set_presence_policy`, `src/client/accessors.rs:291`), porque o modo anônimo decide
    /// a presença.
    /// Motor: `presence().set` (`src/features/presence.rs:83`).
    ///
    /// # Errors
    ///
    /// Sem conexão, ou sem nome de exibição ainda.
    async fn definir_presenca(&self, presenca: Presenca) -> Result<(), ErroMotor>;

    /// Passa a receber a presença do contato.
    /// Motor: `presence().subscribe` (`src/features/presence.rs:139`).
    ///
    /// # Errors
    ///
    /// Sem conexão.
    async fn assinar_presenca(&self, jid: &Jid) -> Result<(), ErroMotor>;

    // Fotos e mídia.

    /// Consulta a foto de perfil de um contato, grupo ou da própria conta; com `id_existente`, a
    /// consulta é condicional.
    /// Motor: `pictures().lookup` (`src/features/pictures.rs:53`).
    ///
    /// # Errors
    ///
    /// [`ErroMotor::FotoNaoDefinida`], [`ErroMotor::FotoSemPermissao`], sem conexão, limite de
    /// pedidos (429 como [`ErroMotor::Servidor`]).
    async fn buscar_foto(
        &self,
        jid: &Jid,
        tamanho: TamanhoFoto,
        id_existente: Option<&str>,
    ) -> Result<ConsultaFoto, ErroMotor>;

    /// Troca a foto da conta ou de um grupo (JPEG já preparado); devolve o ID novo.
    /// Motor: `profile().set_profile_picture` (`src/features/profile.rs:265`) ou
    /// `groups().set_profile_picture` (`src/features/groups.rs:4031`).
    ///
    /// # Errors
    ///
    /// Imagem vazia, sem permissão de admin, sem conexão.
    async fn definir_foto(&self, alvo: &AlvoFoto, jpeg: Vec<u8>) -> Result<String, ErroMotor>;

    /// Remove a foto da conta ou de um grupo.
    /// Motor: `profile().remove_profile_picture` (`src/features/profile.rs:280`) ou
    /// `groups().remove_profile_picture` (`src/features/groups.rs:4047`).
    ///
    /// # Errors
    ///
    /// Sem permissão de admin, sem conexão.
    async fn remover_foto(&self, alvo: &AlvoFoto) -> Result<(), ErroMotor>;

    /// Cifra e sobe a mídia ao CDN.
    /// Motor: `Client::upload` (`src/upload.rs:529`).
    ///
    /// # Errors
    ///
    /// Sem conexão, falha do CDN.
    async fn subir_midia(&self, dados: Vec<u8>, tipo: TipoMidia)
    -> Result<MidiaEnviada, ErroMotor>;

    /// Baixa e decifra a mídia direto no arquivo `destino`; devolve o tamanho gravado.
    /// Motor: `Client::download_to_writer` (`src/download.rs:1467`).
    ///
    /// # Errors
    ///
    /// [`ErroMotor::MidiaVencida`] quando o CDN recusa a referência com 403, 404 ou 410; o 401 que
    /// sobrevive à renovação do token pelo motor vira [`ErroMotor::Servidor`] (classificação em
    /// [`ErroMotor::de_recusa_midia`]); falha de rede ou de escrita.
    async fn baixar_midia(&self, midia: &MidiaBaixavel, destino: &Path) -> Result<u64, ErroMotor>;

    /// Baixa e decifra só o começo da mídia: pelo menos `bytes`, ou ela inteira quando é menor. É
    /// como o WhatsApp Web tira a prévia do vídeo sem baixar o arquivo. A assinatura da mídia cobre
    /// o arquivo inteiro, então este trecho não é conferido: serve para a prévia, nunca para guardar
    /// como a mídia.
    ///
    /// # Errors
    ///
    /// Os de [`Motor::baixar_midia`], menos os de escrita.
    async fn baixar_inicio(&self, midia: &MidiaBaixavel, bytes: u64) -> Result<Vec<u8>, ErroMotor>;

    /// Pede ao celular que suba de novo uma mídia vencida e espera a resposta; devolve o caminho
    /// direto novo, para o serviço trocar na mensagem e baixar de novo. É o contorno da falta de
    /// evento de reenvio de mídia na whatsapp-rust.
    /// Motor: `media_reupload().request` (`src/features/media_reupload.rs:265`).
    ///
    /// # Errors
    ///
    /// [`ErroMotor::MidiaIndisponivel`] quando o celular não tem mais a mídia;
    /// [`ErroMotor::PrazoEsgotado`] sem resposta.
    async fn reenviar_midia(
        &self,
        alvo: &RefMensagem,
        chave_midia: &[u8; 32],
    ) -> Result<String, ErroMotor>;

    // Grupos.

    /// Dados completos de um grupo.
    /// Motor: `groups().fetch_metadata` (`src/features/groups.rs:2181`).
    ///
    /// # Errors
    ///
    /// A conta não participa, sem conexão.
    async fn buscar_grupo(&self, grupo: &Jid) -> Result<InfoGrupo, ErroMotor>;

    /// Todos os grupos de que a conta participa, com participantes.
    /// Motor: `Client::execute` com `GroupParticipatingIq` (`wacore/src/iq/groups.rs:1810`), um IQ
    /// só com os grupos e os participantes; o `groups().list_participating` traz só o resumo, e o
    /// `community().fetch_participating_metadata` só as comunidades.
    ///
    /// # Errors
    ///
    /// Sem conexão.
    async fn listar_grupos(&self) -> Result<Vec<InfoGrupo>, ErroMotor>;

    /// Adiciona, remove, promove ou rebaixa participantes.
    /// Motor: `groups().add_participants`, `remove_participants`, `promote_participants` e
    /// `demote_participants` (`src/features/groups.rs:2409`, `:3495`, `:3582` e `:3594`).
    ///
    /// # Errors
    ///
    /// Sem permissão de admin, sem conexão.
    async fn alterar_participantes(
        &self,
        grupo: &Jid,
        participantes: &[Jid],
        mudanca: MudancaParticipantes,
    ) -> Result<Vec<ResultadoParticipante>, ErroMotor>;

    /// Troca o nome do grupo.
    /// Motor: `groups().set_subject` (`src/features/groups.rs:2324`).
    ///
    /// # Errors
    ///
    /// Nome inválido, sem permissão, sem conexão.
    async fn definir_nome_grupo(&self, grupo: &Jid, nome: &str) -> Result<(), ErroMotor>;

    /// Troca ou apaga (`None`) a descrição do grupo.
    /// Motor: `groups().set_description` (`src/features/groups.rs:2348`), com
    /// `PreviousDescription::Resolve`.
    ///
    /// # Errors
    ///
    /// Sem permissão, descrição trocada por outro aparelho no meio, sem conexão.
    async fn definir_descricao_grupo(
        &self,
        grupo: &Jid,
        descricao: Option<&str>,
    ) -> Result<(), ErroMotor>;

    /// Sai do grupo.
    /// Motor: `groups().leave` (`src/features/groups.rs:2398`).
    ///
    /// # Errors
    ///
    /// Sem conexão.
    async fn sair_do_grupo(&self, grupo: &Jid) -> Result<(), ErroMotor>;

    /// Cria um grupo com os participantes e devolve os dados dele.
    /// Motor: `groups().create_group` (`src/features/groups.rs:2278`).
    ///
    /// # Errors
    ///
    /// Nome inválido, sem conexão.
    async fn criar_grupo(&self, nome: &str, participantes: &[Jid]) -> Result<InfoGrupo, ErroMotor>;

    /// Prévia do grupo pelo código do link de convite, sem entrar.
    /// Motor: `groups().get_invite_info` (`src/features/groups.rs:3708`).
    ///
    /// # Errors
    ///
    /// [`ErroMotor::ConviteInvalido`] e [`ErroMotor::ConviteRevogado`]
    /// (ver [`ErroMotor::de_recusa_convite`]).
    async fn consultar_convite(&self, codigo: &str) -> Result<InfoGrupo, ErroMotor>;

    /// Entra no grupo pelo código do link de convite.
    /// Motor: `groups().join_with_invite_code` (`src/features/groups.rs:3675`).
    ///
    /// # Errors
    ///
    /// [`ErroMotor::ConviteInvalido`] e [`ErroMotor::ConviteRevogado`].
    async fn entrar_por_convite(&self, codigo: &str) -> Result<EntradaGrupo, ErroMotor>;

    /// Link de convite do grupo; `redefinir` invalida o anterior.
    /// Motor: `groups().get_invite_link` (`src/features/groups.rs:3606`).
    ///
    /// # Errors
    ///
    /// Sem permissão de admin, sem conexão.
    async fn link_de_convite(&self, grupo: &Jid, redefinir: bool) -> Result<String, ErroMotor>;

    /// Liga ou desliga "só admins enviam mensagens".
    /// Motor: `groups().set_announce` (`src/features/groups.rs:3630`).
    ///
    /// # Errors
    ///
    /// Sem permissão de admin, sem conexão.
    async fn definir_so_admins_enviam(&self, grupo: &Jid, ligar: bool) -> Result<(), ErroMotor>;

    /// Liga ou desliga "só admins editam os dados do grupo".
    /// Motor: `groups().set_locked` (`src/features/groups.rs:3619`).
    ///
    /// # Errors
    ///
    /// Sem permissão de admin, sem conexão.
    async fn definir_so_admins_editam(&self, grupo: &Jid, ligar: bool) -> Result<(), ErroMotor>;

    /// Liga ou desliga a aprovação de entrada por admin.
    /// Motor: `groups().set_membership_approval` (`src/features/groups.rs:3662`).
    ///
    /// # Errors
    ///
    /// Sem permissão de admin, sem conexão.
    async fn definir_aprovacao_entrada(&self, grupo: &Jid, ligar: bool) -> Result<(), ErroMotor>;

    /// Temporizador de mensagens temporárias da conversa, em segundos (0 desliga).
    /// Motor: `groups().set_ephemeral` (`src/features/groups.rs:3648`) nos grupos e
    /// `Client::set_chat_disappearing_timer` (`src/client/iq_ops.rs:476`) nas conversas diretas.
    ///
    /// # Errors
    ///
    /// Sem permissão de admin, sem conexão.
    async fn definir_temporizador(&self, chat: &Jid, segundos: u32) -> Result<(), ErroMotor>;

    // Contatos e conta.

    /// Recado e ID da foto dos usuários.
    /// Motor: `contacts().get_user_info` (`src/features/contacts.rs:231`).
    ///
    /// # Errors
    ///
    /// Sem conexão.
    async fn buscar_usuarios(&self, jids: &[Jid]) -> Result<Vec<InfoUsuario>, ErroMotor>;

    /// Quais telefones têm WhatsApp.
    /// Motor: `contacts().is_on_whatsapp` (`src/features/contacts.rs:150`).
    ///
    /// # Errors
    ///
    /// Sem conexão.
    async fn numeros_no_whatsapp(
        &self,
        telefones: &[Jid],
    ) -> Result<Vec<ResultadoNumero>, ErroMotor>;

    /// Lista de bloqueados.
    /// Motor: `blocking().get_blocklist` (`src/features/blocking.rs:97`).
    ///
    /// # Errors
    ///
    /// Sem conexão.
    async fn lista_de_bloqueio(&self) -> Result<Vec<Jid>, ErroMotor>;

    /// Bloqueia ou desbloqueia o contato. Telefone cujo par `@lid` a sessão não conhece tem o par
    /// buscado no servidor (`contacts().get_user_info`) e o pedido repetido uma vez.
    /// Motor: `blocking().block` e `unblock` (`src/features/blocking.rs:67` e `:79`).
    ///
    /// # Errors
    ///
    /// Sem conexão; [`ErroMotor::NumeroSemWhatsApp`] quando o servidor não tem `@lid` para o
    /// telefone.
    async fn bloquear(&self, jid: &Jid, bloquear: bool) -> Result<(), ErroMotor>;

    /// Troca o recado ("sobre") da conta.
    /// Motor: `profile().set_status_text` (`src/features/profile.rs:141`).
    ///
    /// # Errors
    ///
    /// Sem conexão.
    async fn definir_recado(&self, texto: &str) -> Result<(), ErroMotor>;

    /// Configurações de privacidade da conta.
    /// Motor: `Client::fetch_privacy_settings` (`src/client/iq_ops.rs:127`).
    ///
    /// # Errors
    ///
    /// Sem conexão.
    async fn buscar_privacidade(&self) -> Result<Vec<ConfiguracaoPrivacidade>, ErroMotor>;

    /// Troca uma configuração de privacidade; `valor` é o do protocolo (`all`, `contacts`...).
    /// Motor: `Client::set_privacy_setting` (`src/client/iq_ops.rs:377`).
    ///
    /// # Errors
    ///
    /// Valor que a categoria não aceita, sem conexão.
    async fn definir_privacidade(
        &self,
        categoria: &CategoriaPrivacidade,
        valor: &str,
    ) -> Result<(), ErroMotor>;

    /// Canais seguidos pela conta.
    /// Motor: `newsletter().list_subscribed` (`src/features/newsletter.rs:465`).
    ///
    /// # Errors
    ///
    /// Sem conexão.
    async fn listar_canais(&self) -> Result<Vec<InfoCanal>, ErroMotor>;

    /// O par `@lid` e telefone que o motor conhece para o JID (de qualquer um dos dois lados).
    /// Motor: `Client::get_lid_pn_entry` (`src/client/lid_pn.rs:1484`).
    ///
    /// # Errors
    ///
    /// Falha do banco da sessão.
    async fn par_lid(&self, jid: &Jid) -> Result<Option<ParLidTelefone>, ErroMotor>;

    // Histórico.

    /// Pede ao celular as mensagens anteriores a `mais_antiga`, com o horário dela em
    /// `em_segundos`; devolve o ID do pedido. O horário vai em segundos, mesmo no campo
    /// `OldestMsgTimestampMS`, e o celular aceita. A resposta chega como
    /// [`EventoMotor::Historico`] de tipo `ON_DEMAND` com esse ID.
    /// Motor: `Client::fetch_message_history` (`src/pdo.rs:1332`).
    ///
    /// # Errors
    ///
    /// Sem conexão.
    async fn pedir_mensagens_antigas(
        &self,
        mais_antiga: &RefMensagem,
        em_segundos: i64,
        quantidade: i32,
    ) -> Result<String, ErroMotor>;

    // Chamadas.

    /// Atende a chamada `id`, que está tocando, com voz em Opus e, com `video`, com a câmera
    /// ligada (só numa oferta de vídeo).
    /// Motor: `client.voip().accept(..).audio_opus(..).video(..).start()` (`src/client/voip.rs:479`).
    ///
    /// # Errors
    ///
    /// A chamada não está mais tocando ou a montagem da mídia falhou.
    async fn atender(
        &self,
        id: &str,
        audio: CanaisAudio,
        video: Option<CanaisVideo>,
    ) -> Result<Box<dyn AlcaChamada>, ErroMotor>;

    /// Recusa a chamada `id`, que está tocando. Sem motivo: a whatsapp-rust não manda "ocupado".
    /// Motor: `client.voip().reject(..)` (`src/client/voip.rs:414`).
    ///
    /// # Errors
    ///
    /// A chamada não está mais tocando ou sem conexão.
    async fn recusar(&self, id: &str) -> Result<(), ErroMotor>;

    /// Liga para `para` (1:1, voz em Opus e, com `video`, já com a câmera ligada). A alça volta assim que a oferta sai; o atendimento chega
    /// como [`crate::EventoChamada::Conectada`]. A whatsapp-rust não tem prazo de toque: quem liga
    /// desliga quando cansar de esperar.
    /// Motor: `client.voip().call(..).audio_opus(..).video(..).start()` (`src/client/voip.rs:490`).
    ///
    /// # Errors
    ///
    /// Sem conexão ou a oferta foi recusada pelo servidor.
    async fn ligar(
        &self,
        para: &Jid,
        audio: CanaisAudio,
        video: Option<CanaisVideo>,
    ) -> Result<Box<dyn AlcaChamada>, ErroMotor>;
}

/// Gravação durável das mensagens recebidas, que o serviço implementa e o motor chama antes de
/// mandar o ACK ao servidor.
///
/// É o gancho de durabilidade da whatsapp-rust (`InboundDurabilityHook::on_messages`,
/// `src/types/durability_hook.rs:103-111`), registrado pelo `zap-motor` no builder
/// (`with_inbound_durability_hook`, `src/client/builder.rs:483`). Hoje o motor:
///
/// 1. junta as mensagens decifradas num lote (uma por vez ao vivo, várias na fila offline);
/// 2. chama o gancho e espera (`src/message/commit_batch.rs:2131-2149`);
/// 3. com `Err`, segura os ACKs e o servidor entrega o lote de novo na próxima conexão;
/// 4. com `Ok`, publica o `Event::Messages` com `hook_committed` ligado e só então manda os ACKs
///    (`src/message/commit_batch.rs:2151` e `:2216-2241`).
///
/// O `zap-motor` traduz o lote para [`MensagemRecebida`] e chama [`GravadorDuravel::gravar_lote`];
/// o `Event::Messages` seguinte, com `hook_committed`, não vira evento de gravação
/// (ver [`EventoMotor::Mensagens`]).
///
/// Regras para quem implementa:
/// - Grava o lote inteiro numa transação, na ordem da fatia, e só devolve `Ok` depois do commit.
/// - É idempotente pela chave (conversa, `id`), com a conversa direta unificada no telefone: uma
///   queda entre o commit e o ACK faz o servidor entregar o lote de novo, e o histórico
///   ([`crate::LoteHistorico`]) pode trazer a mesma mensagem.
/// - Efeito colateral (SSE, automação, Hermes, regras de mensagem nova) sai só para a mensagem
///   que a gravação inseriu de fato, e depois do commit. Mensagem que já estava gravada, numa
///   reentrega, não repete nada.
/// - Não espera, dentro da chamada, nenhum envio que alcance um remetente do lote, inclusive para
///   grupo em que ele participa: o motor segura a trava de sessão desse remetente durante a
///   chamada. Resposta automática sai em outra tarefa, que não é aguardada aqui.
/// - Demora aqui segura a recepção inteira: grave e volte.
#[async_trait]
pub trait GravadorDuravel: Send + Sync {
    /// Grava o lote de mensagens.
    ///
    /// # Errors
    ///
    /// [`ErroGravacao`] quando a transação não foi confirmada; nada do lote pode ficar gravado
    /// pela metade sem poder ser regravado.
    async fn gravar_lote(&self, lote: &[MensagemRecebida]) -> Result<(), ErroGravacao>;
}

/// Destino dos eventos do motor, que o serviço implementa.
///
/// # Entrega
///
/// O `zap-motor` chama [`ReceptorEventos::receber`] uma vez por evento, na ordem em que a
/// whatsapp-rust os despacha, a partir de uma única fila ordenada (o
/// `EventHandler::handle_event`, `wacore/src/types/events.rs:411-414`, que só enfileira, ou o
/// `ChannelEventHandler::unbounded`, `:461-474`, esvaziado por uma tarefa só). O
/// [`EventoMotor::FimSincronizacaoAppState`] entra por essa mesma fila, depois do retorno de
/// [`Motor::ressincronizar_app_state`]; a tarefa que pediu a ressincronização nunca chama
/// `receber` direto, senão o fim passaria à frente de mutações ainda na fila
/// (`src/features/app_state_resync.rs:59-66`: o retorno garante o despacho, não a entrega).
/// Quem implementa só enfileira, sem bloquear e sem descartar, numa fila sem limite.
///
/// # Ordem entre o gancho e este receptor
///
/// As mensagens chegam pelo [`GravadorDuravel`] e os demais eventos por aqui, sem ordem entre os
/// dois caminhos. Reação, edição, revogação e voto são mensagens e vão pelo gancho, também sem
/// ordem garantida em relação à mensagem original de outro remetente. O serviço tolera um evento
/// sobre mensagem ainda não gravada, sem falhar e sem criar a mensagem:
///
/// - [`EventoMotor::Recibo`]: o estado da mensagem é um `UPDATE` que não acha linha e o recibo se
///   perde; o recibo de participante em grupo fica na tabela própria e aparece quando a mensagem
///   chegar; a leitura em outro aparelho ignora os IDs desconhecidos.
/// - Reação: grava na tabela própria, sem exigir a mensagem, e aparece quando ela chegar.
/// - Edição e revogação: sem a original, são ignoradas.
/// - Voto: sem a enquete no histórico, é ignorado.
/// - [`EventoMotor::Estrela`] e as demais mutações sobre mensagem: `UPDATE` sem efeito.
///
/// # Adiados da sincronização completa
///
/// A whatsapp-rust emite eventos na sincronização inicial do app state, com `from_full_sync`,
/// inclusive na que segue o pareamento (`src/client/app_state.rs:2971-2982`). Na sincronização
/// completa as ações chegam sem ordem garantida e a limpeza preserva só as mensagens com estrela,
/// então o serviço segue esta regra:
///
/// 1. [`EventoMotor::ConversaLimpa`], [`EventoMotor::ConversaApagada`] e
///    [`EventoMotor::ApagadaParaMim`] com `de_sincronizacao_completa` nunca se aplicam na hora:
///    entram numa fila de adiados.
/// 2. A fila é aplicada no próximo [`EventoMotor::FimSincronizacaoAppState`] de sucesso
///    ([`crate::RelatorioSincronizacao::completo`]), depois das estrelas da mesma sincronização,
///    que chegaram antes dele pela mesma fila.
/// 3. Adiado que chega sem ressincronização em andamento (a sincronização que segue o pareamento,
///    as coleções não críticas depois do [`EventoMotor::Conectado`]) leva o serviço a pedir
///    [`Motor::ressincronizar_app_state`], que produz o fim.
/// 4. Ressincronização com `Err`, ou fim com relatório incompleto: a fila fica pendente para a
///    próxima. Na dúvida, não apaga.
/// 5. A fila fica só em memória: se o processo cair, os adiados se perdem e nada é apagado, que
///    é o lado seguro.
pub trait ReceptorEventos: Send + Sync {
    /// Recebe um evento.
    fn receber(&self, evento: EventoMotor);
}
