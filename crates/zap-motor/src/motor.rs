//! O [`MotorWhatsApp`]: o cliente da whatsapp-rust atrás do trait [`Motor`] do contrato.
//!
//! Cada método chama a fachada que o contrato cita e traduz o erro tipado dela com as funções de
//! [`crate::traducao`]. A montagem do que o motor manda fica em [`crate::envio`], e a conversão
//! dos dados de grupos, contas e mídia em [`crate::grupos`], [`crate::contas`] e [`crate::midia`].

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use wacore_binary::{Jid, JidExt};
use waproto::whatsapp as wa;
use whatsapp_rust::bot::{Bot, BotHandle};
use whatsapp_rust::download::{DownloadLimits, MediaRoute};
use whatsapp_rust::http::UreqHttpClient;
use whatsapp_rust::pair_code::{CompanionWebClientType, PairCodeOptions, PairError};
use whatsapp_rust::types::events::Subscription;
use whatsapp_rust::upload::UploadOptions;
use whatsapp_rust::wacore::iq::groups::GroupParticipatingIq;
use whatsapp_rust::wacore::reporting_token::generate_message_secret;
use whatsapp_rust::wacore::store::DevicePropsOverride;
use whatsapp_rust::wacore::store::device::default_history_sync_config;
use whatsapp_rust::{
    AppStateResyncMode, AppStateResyncReport, ChatActivity, Client, DeregistrationOutcome,
    EditRequest, GroupCreateOptions, GroupDescription, GroupMetadata, GroupParticipantOptions,
    GroupSubject, MediaReuploadRequest, MembershipApprovalMode, PollRef, PresencePolicy,
    PresenceStatus, PreviousDescription, ProfilePictureRequest, ProfilePictureTarget,
    PushNameOutcome, SendError, SendRequest, WAPatchName, schemas,
};

use zap_motor_contrato::{
    AlcaChamada, AlvoFoto, CanaisAudio, CanaisVideo, CategoriaPrivacidade, ColecaoAppState,
    ConfiguracaoPrivacidade, ConsultaFoto, EntradaGrupo, ErroMotor, EstadoConversa,
    GravadorDuravel, InfoCanal, InfoGrupo, InfoUsuario, MidiaBaixavel, MidiaEnviada,
    ModoRessincronizacao, Motor, MudancaParticipantes, ParLidTelefone, PedidoEnvio, Presenca,
    ReceptorEventos, RefEnquete, RefMensagem, RelatorioSincronizacao, ResultadoEnvio,
    ResultadoNumero, ResultadoParticipante, Silencio, TamanhoFoto, TipoLeitura, TipoMidia,
    async_trait,
};

use crate::chamadas::{AlcaWhatsApp, Ofertas, pontas_de_video};
use crate::confirmacao::Confirmacoes;
use crate::contas::{
    categoria_do_motor, com_par_lid, configuracao_privacidade, consultar_bloqueio, info_canal,
    info_usuarios, resultado_numero, valor_privacidade,
};
use crate::envio::{
    Recibo, montar_enquete, opcoes_envio, opcoes_limpeza, recibo, referencia, resultado_envio,
    segredo_da_enquete, sem_cifra_de_conversa, valor_favoritas, voto_cifrado,
};
use crate::erro::ErroInicio;
use crate::esvaziador::{AvisoFim, ConsultaBloqueio, FonteIdentidade, criar_fila};
use crate::gancho::GanchoDurabilidade;
use crate::grupos::{entrada_grupo, grupo_criado, info_grupo, resultado_participante};
use crate::historico::Identidade;
use crate::midia::{
    PRAZO_SEM_PROGRESSO, caminho_reenviado, cliente_http, consulta_foto, criar_destino,
    midia_enviada, parte, tipo_foto, tipo_midia,
};
use crate::sessao::abrir_sessao;
use crate::traducao::{
    erro_app_state, erro_canal, erro_chamada, erro_contato, erro_convite, erro_download,
    erro_enquete, erro_envio_com_conexao, erro_estado_conversa, erro_grupo, erro_iq, erro_pdo,
    erro_perfil, erro_presenca, erro_recibo, erro_reenvio, erro_referencia, erro_upload,
    texto_invalido,
};

/// Nome com que o motor se apresenta ao WhatsApp (o `os` das device props).
const NOME_APARELHO: &str = "zapPessoal";

/// Prefixo dos erros da biblioteca no pareamento.
const PREFIXO_ERRO_PAREAMENTO: &str = "gerando código de pareamento: ";

/// Quanto um envio espera o `<ack>` do servidor depois de escrever a mensagem, para saber se ele a
/// recusou; dentro do prazo do serviço (`zap_sock::PRAZO_ENVIO`, 45 s), que conta também a cifra e
/// o envio.
const PRAZO_CONFIRMACAO: Duration = Duration::from_secs(30);

/// Quanto o pareamento espera o socket abrir antes de pedir o código.
const PRAZO_SOCKET_PAREAMENTO: Duration = Duration::from_secs(30);

/// O silêncio do contrato vem em segundos; o `mute_chat_until`, em milissegundos.
const MILISSEGUNDOS_POR_SEGUNDO: i64 = 1000;

/// O motor do WhatsApp de uma conta, sobre a whatsapp-rust.
///
/// Os eventos seguem por uma fila só, em ordem, até o [`ReceptorEventos`]; as mensagens ao vivo
/// passam antes pelo [`GravadorDuravel`], e o ACK só sai depois que ele grava.
pub struct MotorWhatsApp {
    cliente: Arc<Client>,
    /// Baixa o começo das mídias ([`Motor::baixar_inicio`]); o resto vai pelo cliente.
    http: UreqHttpClient,
    aviso_fim: AvisoFim,
    /// A execução do cliente (conexão e reconexão); `None` enquanto não começou e depois de
    /// [`MotorWhatsApp::desconectar`].
    execucao: Mutex<Option<BotHandle>>,
    inscricao: Subscription,
    /// Os envios à espera do `<ack>`, que traz a recusa do servidor.
    confirmacoes: Arc<Confirmacoes>,
    inscricao_confirmacoes: Subscription,
    esvaziador: tokio::task::JoinHandle<()>,
    /// As chamadas que estão tocando, alimentadas pela fila de eventos.
    ofertas: Ofertas,
}

impl MotorWhatsApp {
    /// Abre a sessão cifrada da conta em `pasta`, monta o cliente e começa a conectar, com
    /// reconexão automática. Sem sessão pareada, o cliente fica à espera do
    /// [`Motor::parear_por_codigo`].
    ///
    /// Precisa de um runtime do tokio multi-thread (`rt-multi-thread`): a fila de eventos roda numa
    /// tarefa própria, e é nela que o lote de histórico é descomprimido e decodificado
    /// (`LazyHistorySync::get`). Num lote grande isso ocupa a thread por um bom tempo; no runtime
    /// de uma thread só, a conexão do cliente pararia junto.
    ///
    /// # Errors
    ///
    /// [`ErroInicio`] quando a sessão não abre (chave errada, SQLite sem SQLCipher, arquivo
    /// corrompido) ou quando a whatsapp-rust recusa a montagem do cliente.
    pub async fn iniciar(
        pasta: &Path,
        chave: &[u8; 32],
        gravador: Arc<dyn GravadorDuravel>,
        receptor: Arc<dyn ReceptorEventos>,
    ) -> Result<Self, ErroInicio> {
        let (motor, bot) = Self::montar(pasta, chave, gravador, receptor).await?;
        Ok(motor.conectar(bot))
    }

    /// Como [`MotorWhatsApp::iniciar`], mas só conecta se a sessão já estiver pareada: é a
    /// abertura do `zap serve`, que não pareia. O telefone da conta vem da sessão gravada, lido
    /// na montagem, sem rede.
    ///
    /// # Errors
    ///
    /// [`ErroInicio::SemSessao`] sem sessão pareada, sem ter conectado, e os de
    /// [`MotorWhatsApp::iniciar`].
    pub async fn iniciar_pareado(
        pasta: &Path,
        chave: &[u8; 32],
        gravador: Arc<dyn GravadorDuravel>,
        receptor: Arc<dyn ReceptorEventos>,
    ) -> Result<Self, ErroInicio> {
        let (motor, bot) = Self::montar(pasta, chave, gravador, receptor).await?;
        if motor.eu().is_none() {
            drop(bot);
            motor.encerrar().await;
            return Err(ErroInicio::SemSessao);
        }
        Ok(motor.conectar(bot))
    }

    /// Desconecta, para a reconexão e espera a fila entregar os eventos que já recebeu.
    pub(crate) async fn encerrar(self) {
        self.desconectar().await;
        let Self {
            cliente,
            http: _,
            aviso_fim,
            execucao: _,
            inscricao,
            confirmacoes: _,
            inscricao_confirmacoes,
            esvaziador,
            ofertas: _,
        } = self;
        drop(inscricao_confirmacoes);
        drop(inscricao);
        drop(aviso_fim);
        drop(cliente);
        if let Err(erro) = esvaziador.await {
            log::error!("a fila de eventos do motor parou com erro: {erro}");
        }
    }

    /// Desconecta e para a reconexão, gravando antes o estado pendente da sessão (o
    /// `BotHandle::shutdown` da whatsapp-rust), sem consumir o motor: é o que o `zap serve` chama no
    /// fim, com o motor ainda compartilhado pelo serviço e pelas conexões abertas do socket. Depois
    /// dela, os pedidos falham com [`ErroMotor::Desconectado`]; chamar de novo não faz nada.
    pub async fn desconectar(&self) {
        let execucao = self
            .execucao
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(execucao) = execucao {
            let relatorio = execucao.shutdown().await;
            log::info!("motor encerrado: {relatorio:?}");
        }
    }

    /// Abre a sessão e monta o cliente com o gancho de durabilidade e a fila de eventos, sem
    /// conectar.
    async fn montar(
        pasta: &Path,
        chave: &[u8; 32],
        gravador: Arc<dyn GravadorDuravel>,
        receptor: Arc<dyn ReceptorEventos>,
    ) -> Result<(Self, Bot), ErroInicio> {
        let sessao = abrir_sessao(pasta, chave).await?;
        let http = cliente_http(PRAZO_SEM_PROGRESSO);
        let bot = Bot::builder()
            .with_backend(sessao)
            .with_http_client(http.clone())
            .with_device_props(dispositivo_zap())
            .with_inbound_durability_hook(GanchoDurabilidade::new(gravador))
            .build()
            .await
            .map_err(|erro| ErroInicio::Cliente(Box::new(erro)))?;
        let cliente = bot.client();
        // A presença global é do serviço (o modo anônimo decide); sem isto o motor se anunciaria
        // online a cada reconexão.
        cliente.set_presence_policy(PresencePolicy::Manual);
        let ofertas = Ofertas::default();
        let (entrada, aviso_fim, esvaziador) = criar_fila(
            receptor,
            fonte_identidade(Arc::downgrade(&cliente)),
            consulta_bloqueio(Arc::downgrade(&cliente)),
            ofertas.clone(),
        );
        let inscricao = cliente.subscribe_handler(entrada);
        let confirmacoes = Arc::new(Confirmacoes::default());
        let inscricao_confirmacoes = cliente.subscribe_handler(confirmacoes.clone());
        let esvaziador = tokio::spawn(esvaziador.esvaziar());
        let motor = Self {
            cliente,
            http,
            aviso_fim,
            execucao: Mutex::new(None),
            inscricao,
            confirmacoes,
            inscricao_confirmacoes,
            esvaziador,
            ofertas,
        };
        Ok((motor, bot))
    }

    /// Começa a conexão do cliente montado, com reconexão automática.
    fn conectar(mut self, bot: Bot) -> Self {
        *self
            .execucao
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner) = Some(bot.spawn());
        self
    }

    /// O telefone da conta, que assina os envios cuja fachada não devolve a identidade usada.
    fn telefone_da_conta(&self) -> Result<Jid, ErroMotor> {
        self.eu().ok_or(ErroMotor::SemSessao)
    }

    /// O erro de um envio, olhando a conexão logo depois da falha.
    fn erro_de_envio(&self, erro: SendError) -> ErroMotor {
        erro_envio_com_conexao(erro, self.conectado())
    }
}

#[async_trait]
impl Motor for MotorWhatsApp {
    fn gerar_id_mensagem(&self) -> String {
        self.cliente.generate_message_id().as_str().to_owned()
    }

    fn conectado(&self) -> bool {
        self.cliente.is_session_ready()
    }

    async fn esperar_conexao(&self, prazo: Duration) -> bool {
        self.cliente.wait_for_session_ready(prazo).await.is_ok()
    }

    fn eu(&self) -> Option<Jid> {
        self.cliente.pn().map(|jid| jid.to_non_ad())
    }

    fn meu_lid(&self) -> Option<Jid> {
        self.cliente.lid().map(|jid| jid.to_non_ad())
    }

    fn nome_proprio(&self) -> String {
        self.cliente.push_name()
    }

    async fn parear_por_codigo(&self, telefone: &str) -> Result<String, ErroMotor> {
        if self.cliente.pn().is_some() {
            return Err(ErroMotor::PedidoInvalido(
                "já existe sessão; apague o sessao.db da pasta de dados para parear de novo".into(),
            ));
        }
        let opcoes = opcoes_pareamento(telefone)?;
        self.cliente
            .wait_for_socket_ready(PRAZO_SOCKET_PAREAMENTO)
            .await
            .map_err(|_| ErroMotor::Desconectado)?;
        // O pedido novo substitui o código que ainda valia: a whatsapp-rust recusa os dois juntos.
        self.cliente.cancel_pair_code().await;
        self.cliente
            .pair_with_code(opcoes)
            .await
            .map_err(erro_pareamento)
    }

    async fn sair(&self) -> Result<(), ErroMotor> {
        if !self.conectado() {
            return Err(ErroMotor::Desconectado);
        }
        resultado_logout(self.cliente.logout().await.deregistration)
    }

    async fn enviar(&self, mut pedido: PedidoEnvio) -> Result<ResultadoEnvio, ErroMotor> {
        let id = pedido
            .id
            .get_or_insert_with(|| self.gerar_id_mensagem())
            .clone();
        let opcoes = opcoes_envio(&pedido)?;
        let espera = self.confirmacoes.esperar(id);
        let PedidoEnvio { para, mensagem, .. } = pedido;
        let resultado = if sem_cifra_de_conversa(&para) {
            // Canal, lista de transmissão e status não são criações E2E: o envio comum assina
            // com o telefone da conta, lido antes para não devolver erro de mensagem já enviada.
            let remetente = self.telefone_da_conta()?;
            let resultado = self
                .cliente
                .send(SendRequest::new(&para, mensagem).with_options(opcoes))
                .await
                .map_err(|erro| self.erro_de_envio(erro))?;
            resultado_envio(resultado, remetente)
        } else {
            let (resultado, criador) = self
                .cliente
                .send_creation_message_with_options(&para, mensagem, opcoes)
                .await
                .map_err(|erro| self.erro_de_envio(erro))?;
            resultado_envio(resultado, criador)
        };
        espera.resultado(PRAZO_CONFIRMACAO).await?;
        Ok(resultado)
    }

    async fn editar(
        &self,
        alvo: &RefMensagem,
        nova: wa::Message,
    ) -> Result<ResultadoEnvio, ErroMotor> {
        let remetente = self.telefone_da_conta()?;
        let resultado = self
            .cliente
            .edit_message(EditRequest::new(referencia(alvo)?, nova))
            .await
            .map_err(|erro| self.erro_de_envio(erro))?;
        Ok(resultado_envio(resultado, remetente))
    }

    async fn revogar(&self, alvo: &RefMensagem) -> Result<ResultadoEnvio, ErroMotor> {
        let remetente = self.telefone_da_conta()?;
        let resultado = self
            .cliente
            .revoke_message(&referencia(alvo)?)
            .await
            .map_err(|erro| self.erro_de_envio(erro))?;
        Ok(resultado_envio(resultado, remetente))
    }

    fn montar_enquete(
        &self,
        pergunta: &str,
        opcoes: &[String],
        escolhas: u32,
    ) -> Result<wa::Message, ErroMotor> {
        montar_enquete(pergunta, opcoes, escolhas, generate_message_secret())
    }

    async fn votar_enquete(
        &self,
        enquete: &RefEnquete,
        opcoes: &[String],
    ) -> Result<ResultadoEnvio, ErroMotor> {
        let segredo = segredo_da_enquete(enquete)?;
        let alvo = PollRef::new(referencia(&enquete.mensagem)?, &enquete.criador, &segredo)
            .map_err(erro_referencia)?;
        let remetente = self.telefone_da_conta()?;
        let resultado = self
            .cliente
            .polls()
            .vote(&alvo, opcoes)
            .await
            .map_err(erro_enquete)?;
        Ok(resultado_envio(resultado, remetente))
    }

    async fn decifrar_voto(
        &self,
        voto: &wa::message::PollUpdateMessage,
        enquete: &RefEnquete,
        eleitor: &Jid,
    ) -> Result<Vec<Vec<u8>>, ErroMotor> {
        let cifrado = voto_cifrado(voto)?;
        let segredo = segredo_da_enquete(enquete)?;
        let alvo = PollRef::new(referencia(&enquete.mensagem)?, &enquete.criador, &segredo)
            .map_err(erro_referencia)?;
        self.cliente
            .polls()
            .decrypt_vote(cifrado, &alvo, eleitor)
            .await
            .map_err(erro_enquete)
    }

    fn hash_opcao_enquete(&self, opcao: &str) -> [u8; 32] {
        whatsapp_rust::wacore::poll::compute_option_hash(opcao)
    }

    async fn arquivar_conversa(
        &self,
        chat: &Jid,
        arquivar: bool,
        intervalo: Option<wa::sync_action_value::SyncActionMessageRange>,
    ) -> Result<(), ErroMotor> {
        let acoes = self.cliente.chat_actions();
        if arquivar {
            acoes.archive_chat(chat, intervalo).await
        } else {
            acoes.unarchive_chat(chat, intervalo).await
        }
        .map_err(erro_app_state)
    }

    async fn fixar_conversa(&self, chat: &Jid, fixar: bool) -> Result<(), ErroMotor> {
        let acoes = self.cliente.chat_actions();
        if fixar {
            acoes.pin_chat(chat).await
        } else {
            acoes.unpin_chat(chat).await
        }
        .map_err(erro_app_state)
    }

    async fn silenciar_conversa(&self, chat: &Jid, silencio: Silencio) -> Result<(), ErroMotor> {
        let acoes = self.cliente.chat_actions();
        match silencio {
            Silencio::Desligado => acoes.unmute_chat(chat).await,
            Silencio::Sempre => acoes.mute_chat(chat).await,
            Silencio::Ate(segundos) => {
                acoes
                    .mute_chat_until(chat, segundos.saturating_mul(MILISSEGUNDOS_POR_SEGUNDO))
                    .await
            }
        }
        .map_err(erro_app_state)
    }

    async fn marcar_conversa_lida(
        &self,
        chat: &Jid,
        lida: bool,
        intervalo: Option<wa::sync_action_value::SyncActionMessageRange>,
    ) -> Result<(), ErroMotor> {
        self.cliente
            .chat_actions()
            .mark_chat_as_read(chat, lida, intervalo)
            .await
            .map_err(erro_app_state)
    }

    async fn marcar_estrela(&self, alvo: &RefMensagem, estrela: bool) -> Result<(), ErroMotor> {
        let alvo = referencia(alvo)?;
        let acoes = self.cliente.chat_actions();
        if estrela {
            acoes.star_message(&alvo).await
        } else {
            acoes.unstar_message(&alvo).await
        }
        .map_err(erro_app_state)
    }

    async fn apagar_conversa(
        &self,
        chat: &Jid,
        apagar_midia: bool,
        intervalo: Option<wa::sync_action_value::SyncActionMessageRange>,
    ) -> Result<(), ErroMotor> {
        self.cliente
            .chat_actions()
            .delete_chat(chat, apagar_midia, intervalo)
            .await
            .map_err(erro_app_state)
    }

    async fn limpar_conversa(
        &self,
        chat: &Jid,
        apagar_estreladas: bool,
        apagar_midia: bool,
        intervalo: Option<wa::sync_action_value::SyncActionMessageRange>,
    ) -> Result<(), ErroMotor> {
        self.cliente
            .chat_actions()
            .clear_chat_with_options(
                chat,
                opcoes_limpeza(apagar_estreladas, apagar_midia),
                intervalo,
            )
            .await
            .map_err(erro_app_state)
    }

    async fn apagar_mensagem_para_mim(
        &self,
        alvo: &RefMensagem,
        apagar_midia: bool,
        em: Option<i64>,
    ) -> Result<(), ErroMotor> {
        self.cliente
            .chat_actions()
            .delete_message_for_me(&referencia(alvo)?, apagar_midia, em)
            .await
            .map_err(erro_app_state)
    }

    async fn definir_nome(&self, nome: &str) -> Result<(), ErroMotor> {
        let resultado = self
            .cliente
            .profile()
            .set_push_name(nome)
            .await
            .map_err(erro_perfil)?;
        match resultado {
            PushNameOutcome::SyncPending { source } => Err(erro_app_state(source)),
            _ => Ok(()),
        }
    }

    async fn manter_arquivadas(&self, manter: bool) -> Result<(), ErroMotor> {
        self.cliente
            .app_state_settings()
            .set_keep_chats_archived(manter)
            .await
            .map_err(erro_app_state)
    }

    async fn definir_favoritas(&self, conversas: &[Jid]) -> Result<(), ErroMotor> {
        let valor = valor_favoritas(conversas, whatsapp_rust::time::now_millis());
        self.cliente
            .send_app_state_action(&schemas::FAVORITES, &[], &valor)
            .await
            .map_err(erro_app_state)
    }

    async fn ressincronizar_app_state(
        &self,
        colecoes: &[ColecaoAppState],
        modo: ModoRessincronizacao,
    ) -> Result<RelatorioSincronizacao, ErroMotor> {
        let colecoes = colecoes_do_motor(colecoes)?;
        let modo = match modo {
            ModoRessincronizacao::Incremental => AppStateResyncMode::Incremental,
            ModoRessincronizacao::Completa => AppStateResyncMode::Snapshot,
        };
        let relatorio = self
            .cliente
            .resync_app_state(colecoes, modo)
            .await
            .map_err(erro_app_state)?;
        let relatorio = relatorio_do_motor(&relatorio);
        // O barramento já recebeu as mutações quando o `resync_app_state` volta; o fim entra na
        // fila depois delas.
        self.aviso_fim.avisar(relatorio.clone());
        Ok(relatorio)
    }

    async fn marcar_lidas(
        &self,
        chat: &Jid,
        remetente: Option<&Jid>,
        ids: &[String],
        tipo: TipoLeitura,
    ) -> Result<(), ErroMotor> {
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        match recibo(tipo) {
            Recibo::Leitura(visibilidade) => {
                self.cliente
                    .mark_as_read_with_visibility(chat, remetente, &ids, visibilidade)
                    .await
            }
            Recibo::Reproducao(visibilidade) => {
                self.cliente
                    .mark_as_played_with_visibility(chat, remetente, &ids, visibilidade)
                    .await
            }
        }
        .map_err(erro_recibo)
    }

    async fn enviar_estado_conversa(
        &self,
        chat: &Jid,
        estado: EstadoConversa,
    ) -> Result<(), ErroMotor> {
        let atividade = match estado {
            EstadoConversa::Digitando => ChatActivity::Typing,
            EstadoConversa::GravandoAudio => ChatActivity::RecordingAudio,
            EstadoConversa::Pausado => ChatActivity::Idle,
        };
        self.cliente
            .chatstate()
            .send(chat, atividade)
            .await
            .map_err(erro_estado_conversa)
    }

    async fn definir_presenca(&self, presenca: Presenca) -> Result<(), ErroMotor> {
        let status = match presenca {
            Presenca::Disponivel => PresenceStatus::Available,
            Presenca::Indisponivel => PresenceStatus::Unavailable,
        };
        self.cliente
            .presence()
            .set(status)
            .await
            .map_err(erro_presenca)
    }

    async fn assinar_presenca(&self, jid: &Jid) -> Result<(), ErroMotor> {
        self.cliente
            .presence()
            .subscribe(jid.clone())
            .await
            .map_err(erro_presenca)
    }

    async fn buscar_foto(
        &self,
        jid: &Jid,
        tamanho: TamanhoFoto,
        id_existente: Option<&str>,
    ) -> Result<ConsultaFoto, ErroMotor> {
        let alvo = if jid.is_group() {
            ProfilePictureTarget::Group(jid)
        } else {
            ProfilePictureTarget::Contact(jid)
        };
        let consulta = self
            .cliente
            .pictures()
            .lookup(ProfilePictureRequest::new(alvo, tipo_foto(tamanho)).existing_id(id_existente))
            .await
            .map_err(erro_contato)?;
        consulta_foto(consulta)
    }

    async fn definir_foto(&self, alvo: &AlvoFoto, jpeg: Vec<u8>) -> Result<String, ErroMotor> {
        let resposta = match alvo {
            AlvoFoto::Propria => self
                .cliente
                .profile()
                .set_profile_picture(jpeg)
                .await
                .map_err(erro_perfil)?,
            AlvoFoto::Grupo(grupo) => self
                .cliente
                .groups()
                .set_profile_picture(grupo.clone(), jpeg)
                .await
                .map_err(erro_grupo)?,
        };
        Ok(resposta.id)
    }

    async fn remover_foto(&self, alvo: &AlvoFoto) -> Result<(), ErroMotor> {
        match alvo {
            AlvoFoto::Propria => self
                .cliente
                .profile()
                .remove_profile_picture()
                .await
                .map_err(erro_perfil)?,
            AlvoFoto::Grupo(grupo) => self
                .cliente
                .groups()
                .remove_profile_picture(grupo.clone())
                .await
                .map_err(erro_grupo)?,
        };
        Ok(())
    }

    async fn subir_midia(
        &self,
        dados: Vec<u8>,
        tipo: TipoMidia,
    ) -> Result<MidiaEnviada, ErroMotor> {
        let resposta = self
            .cliente
            .upload(dados, tipo_midia(tipo), UploadOptions::default())
            .await
            .map_err(erro_upload)?;
        Ok(midia_enviada(resposta))
    }

    async fn baixar_midia(&self, midia: &MidiaBaixavel, destino: &Path) -> Result<u64, ErroMotor> {
        let arquivo = criar_destino(destino).await?;
        let arquivo = self
            .cliente
            .download_to_writer(parte(midia).baixavel(), arquivo, DownloadLimits::default())
            .await
            .map_err(erro_download)?;
        let gravado = tokio::fs::File::from_std(arquivo)
            .metadata()
            .await
            .map_err(|erro| {
                ErroMotor::Motor(format!("lendo o tamanho de {}: {erro}", destino.display()))
            })?;
        Ok(gravado.len())
    }

    async fn baixar_inicio(&self, midia: &MidiaBaixavel, bytes: u64) -> Result<Vec<u8>, ErroMotor> {
        let rota = MediaRoute::from(
            &self
                .cliente
                .refresh_media_conn(false)
                .await
                .map_err(erro_iq)?,
        );
        let parte = parte(midia);
        crate::trecho::baixar_inicio(&self.http, parte.baixavel(), &rota, bytes).await
    }

    async fn reenviar_midia(
        &self,
        alvo: &RefMensagem,
        chave_midia: &[u8; 32],
    ) -> Result<String, ErroMotor> {
        let pedido = MediaReuploadRequest {
            target: referencia(alvo)?,
            media_key: chave_midia,
        };
        let resultado = self
            .cliente
            .media_reupload()
            .request(&pedido)
            .await
            .map_err(erro_reenvio)?;
        caminho_reenviado(resultado)
    }

    async fn buscar_grupo(&self, grupo: &Jid) -> Result<InfoGrupo, ErroMotor> {
        let grupo = self
            .cliente
            .groups()
            .fetch_metadata(grupo)
            .await
            .map_err(erro_grupo)?;
        Ok(info_grupo(grupo))
    }

    async fn listar_grupos(&self) -> Result<Vec<InfoGrupo>, ErroMotor> {
        // Um IQ só com todos os grupos e participantes; o `list_participating` da fachada traz
        // só o resumo, sem participantes.
        let resposta = self
            .cliente
            .execute(GroupParticipatingIq::new())
            .await
            .map_err(erro_iq)?;
        Ok(resposta
            .groups
            .into_iter()
            .map(|grupo| info_grupo(GroupMetadata::from(grupo)))
            .collect())
    }

    async fn alterar_participantes(
        &self,
        grupo: &Jid,
        participantes: &[Jid],
        mudanca: MudancaParticipantes,
    ) -> Result<Vec<ResultadoParticipante>, ErroMotor> {
        let grupos = self.cliente.groups();
        let grupo = grupo.clone();
        let respostas = match mudanca {
            MudancaParticipantes::Adicionar => grupos.add_participants(grupo, participantes).await,
            MudancaParticipantes::Remover => grupos.remove_participants(grupo, participantes).await,
            MudancaParticipantes::Promover => {
                grupos.promote_participants(grupo, participantes).await
            }
            MudancaParticipantes::Rebaixar => {
                grupos.demote_participants(grupo, participantes).await
            }
        }
        .map_err(erro_grupo)?;
        Ok(respostas.into_iter().map(resultado_participante).collect())
    }

    async fn definir_nome_grupo(&self, grupo: &Jid, nome: &str) -> Result<(), ErroMotor> {
        let nome = GroupSubject::new(nome).map_err(texto_invalido)?;
        self.cliente
            .groups()
            .set_subject(grupo.clone(), nome)
            .await
            .map_err(erro_grupo)
    }

    async fn definir_descricao_grupo(
        &self,
        grupo: &Jid,
        descricao: Option<&str>,
    ) -> Result<(), ErroMotor> {
        let descricao = descricao
            .map(GroupDescription::new)
            .transpose()
            .map_err(texto_invalido)?;
        self.cliente
            .groups()
            .set_description(grupo.clone(), descricao, PreviousDescription::Resolve)
            .await
            .map_err(erro_grupo)
    }

    async fn sair_do_grupo(&self, grupo: &Jid) -> Result<(), ErroMotor> {
        self.cliente
            .groups()
            .leave(grupo.clone())
            .await
            .map_err(erro_grupo)
    }

    async fn criar_grupo(&self, nome: &str, participantes: &[Jid]) -> Result<InfoGrupo, ErroMotor> {
        let opcoes = GroupCreateOptions::new(nome).with_participants(
            participantes
                .iter()
                .cloned()
                .map(GroupParticipantOptions::new)
                .collect(),
        );
        let criado = self
            .cliente
            .groups()
            .create_group(opcoes)
            .await
            .map_err(erro_grupo)?;
        Ok(grupo_criado(criado.metadata, criado.participant_errors))
    }

    async fn consultar_convite(&self, codigo: &str) -> Result<InfoGrupo, ErroMotor> {
        let grupo = self
            .cliente
            .groups()
            .get_invite_info(codigo)
            .await
            .map_err(erro_convite)?;
        Ok(info_grupo(grupo))
    }

    async fn entrar_por_convite(&self, codigo: &str) -> Result<EntradaGrupo, ErroMotor> {
        let entrada = self
            .cliente
            .groups()
            .join_with_invite_code(codigo)
            .await
            .map_err(erro_convite)?;
        Ok(entrada_grupo(entrada))
    }

    async fn link_de_convite(&self, grupo: &Jid, redefinir: bool) -> Result<String, ErroMotor> {
        self.cliente
            .groups()
            .get_invite_link(grupo.clone(), redefinir)
            .await
            .map_err(erro_grupo)
    }

    async fn definir_so_admins_enviam(&self, grupo: &Jid, ligar: bool) -> Result<(), ErroMotor> {
        self.cliente
            .groups()
            .set_announce(grupo.clone(), ligar)
            .await
            .map_err(erro_grupo)
    }

    async fn definir_so_admins_editam(&self, grupo: &Jid, ligar: bool) -> Result<(), ErroMotor> {
        self.cliente
            .groups()
            .set_locked(grupo.clone(), ligar)
            .await
            .map_err(erro_grupo)
    }

    async fn definir_aprovacao_entrada(&self, grupo: &Jid, ligar: bool) -> Result<(), ErroMotor> {
        let modo = if ligar {
            MembershipApprovalMode::On
        } else {
            MembershipApprovalMode::Off
        };
        self.cliente
            .groups()
            .set_membership_approval(grupo.clone(), modo)
            .await
            .map_err(erro_grupo)
    }

    async fn definir_temporizador(&self, chat: &Jid, segundos: u32) -> Result<(), ErroMotor> {
        if chat.is_group() {
            self.cliente
                .groups()
                .set_ephemeral(chat.clone(), segundos)
                .await
                .map_err(erro_grupo)
        } else {
            self.cliente
                .set_chat_disappearing_timer(chat.clone(), segundos)
                .await
                .map(|_| ())
                .map_err(|erro| self.erro_de_envio(erro))
        }
    }

    async fn buscar_usuarios(&self, jids: &[Jid]) -> Result<Vec<InfoUsuario>, ErroMotor> {
        let respostas = self
            .cliente
            .contacts()
            .get_user_info(jids)
            .await
            .map_err(erro_contato)?;
        Ok(info_usuarios(jids, respostas))
    }

    async fn numeros_no_whatsapp(
        &self,
        telefones: &[Jid],
    ) -> Result<Vec<ResultadoNumero>, ErroMotor> {
        let respostas = self
            .cliente
            .contacts()
            .is_on_whatsapp(telefones)
            .await
            .map_err(erro_contato)?;
        Ok(respostas.into_iter().map(resultado_numero).collect())
    }

    async fn lista_de_bloqueio(&self) -> Result<Vec<Jid>, ErroMotor> {
        consultar_bloqueio(&self.cliente).await
    }

    async fn bloquear(&self, jid: &Jid, bloquear: bool) -> Result<(), ErroMotor> {
        let bloqueio = self.cliente.blocking();
        let operacao = || async {
            if bloquear {
                bloqueio.block(jid).await
            } else {
                bloqueio.unblock(jid).await
            }
        };
        let buscar_par = || async {
            self.cliente
                .contacts()
                .get_user_info(std::slice::from_ref(jid))
                .await
                .map(drop)
                .map_err(erro_contato)
        };
        com_par_lid(jid, operacao, buscar_par).await
    }

    async fn definir_recado(&self, texto: &str) -> Result<(), ErroMotor> {
        self.cliente
            .profile()
            .set_status_text(texto)
            .await
            .map_err(erro_perfil)
    }

    async fn buscar_privacidade(&self) -> Result<Vec<ConfiguracaoPrivacidade>, ErroMotor> {
        let resposta = self
            .cliente
            .fetch_privacy_settings()
            .await
            .map_err(erro_iq)?;
        Ok(resposta
            .settings
            .iter()
            .map(configuracao_privacidade)
            .collect())
    }

    async fn definir_privacidade(
        &self,
        categoria: &CategoriaPrivacidade,
        valor: &str,
    ) -> Result<(), ErroMotor> {
        let categoria = categoria_do_motor(categoria);
        let valor = valor_privacidade(&categoria, valor)?;
        self.cliente
            .set_privacy_setting(categoria, valor)
            .await
            .map(|_| ())
            .map_err(erro_iq)
    }

    async fn listar_canais(&self) -> Result<Vec<InfoCanal>, ErroMotor> {
        let canais = self
            .cliente
            .newsletter()
            .list_subscribed()
            .await
            .map_err(erro_canal)?;
        Ok(canais.into_iter().map(info_canal).collect())
    }

    async fn par_lid(&self, jid: &Jid) -> Result<Option<ParLidTelefone>, ErroMotor> {
        let par = self
            .cliente
            .get_lid_pn_entry(jid)
            .await
            .map_err(|erro| ErroMotor::Motor(format!("lendo o par @lid e telefone: {erro}")))?;
        Ok(par.map(|par| ParLidTelefone {
            lid: Jid::lid(&*par.lid),
            telefone: Jid::pn(&*par.phone_number),
        }))
    }

    async fn pedir_mensagens_antigas(
        &self,
        mais_antiga: &RefMensagem,
        em_segundos: i64,
        quantidade: i32,
    ) -> Result<String, ErroMotor> {
        // O campo do pedido se chama `oldest_msg_timestamp_ms`, mas o celular espera segundos.
        self.cliente
            .fetch_message_history(
                mais_antiga.chat(),
                mais_antiga.id(),
                mais_antiga.de_mim(),
                em_segundos,
                quantidade,
            )
            .await
            .map_err(erro_pdo)
    }

    async fn atender(
        &self,
        id: &str,
        audio: CanaisAudio,
        video: Option<CanaisVideo>,
    ) -> Result<Box<dyn AlcaChamada>, ErroMotor> {
        let cliente = &self.cliente;
        self.ofertas
            .usar(id, |oferta| async move {
                let voip = cliente.voip();
                let mut aceite = voip
                    .accept(&oferta)
                    .audio_opus(audio.microfone, audio.alto_falante);
                if let Some(video) = video {
                    let (fonte, tela) = pontas_de_video(video);
                    aceite = aceite.video(fonte, tela);
                }
                let resultado = aceite
                    .start()
                    .await
                    .map(|chamada| {
                        Box::new(AlcaWhatsApp::nova(chamada, false)) as Box<dyn AlcaChamada>
                    })
                    .map_err(erro_chamada);
                (oferta, resultado)
            })
            .await
    }

    async fn recusar(&self, id: &str) -> Result<(), ErroMotor> {
        let cliente = &self.cliente;
        self.ofertas
            .usar(id, |oferta| async move {
                let resultado = cliente.voip().reject(&oferta).await.map_err(erro_chamada);
                (oferta, resultado)
            })
            .await
    }

    async fn ligar(
        &self,
        para: &Jid,
        audio: CanaisAudio,
        video: Option<CanaisVideo>,
    ) -> Result<Box<dyn AlcaChamada>, ErroMotor> {
        let voip = self.cliente.voip();
        let mut oferta = voip
            .call(para)
            .audio_opus(audio.microfone, audio.alto_falante);
        if let Some(video) = video {
            let (fonte, tela) = pontas_de_video(video);
            oferta = oferta.video(fonte, tela);
        }
        let chamada = oferta.start().await.map_err(erro_chamada)?;
        Ok(Box::new(AlcaWhatsApp::nova(chamada, true)))
    }
}

/// As device props com que o motor se apresenta: os "zapPessoal", versão 1.0.0. O tipo de
/// plataforma fica no padrão.
///
/// O pedido de histórico parte do padrão da whatsapp-rust e acrescenta dois campos que ela deixa
/// em branco: cota de 10240 MB e miniaturas dos últimos 60 dias. São eles que dizem ao celular
/// quanto histórico e quantas miniaturas mandar no pareamento.
fn dispositivo_zap() -> DevicePropsOverride {
    let mut versao = wa::device_props::AppVersion::default();
    versao.primary = Some(1);
    versao.secondary = Some(0);
    versao.tertiary = Some(0);
    let mut historico = default_history_sync_config();
    historico.storage_quota_mb = Some(10240);
    historico.thumbnail_sync_days_limit = Some(60);
    DevicePropsOverride::new()
        .with_os(NOME_APARELHO)
        .with_version(versao)
        .with_history_sync_config(historico)
}

/// As opções do pedido de código: Chrome no Linux (`"Chrome (Linux)"`), com notificação no
/// celular.
///
/// Do telefone ficam só os dígitos; tamanho e zero à esquerda a whatsapp-rust confere
/// (`PairCodeError`). Sem dígito nenhum, recusa aqui, sem esperar o socket.
fn opcoes_pareamento(telefone: &str) -> Result<PairCodeOptions, ErroMotor> {
    let digitos: String = telefone.chars().filter(char::is_ascii_digit).collect();
    if digitos.is_empty() {
        return Err(ErroMotor::PedidoInvalido(format!(
            "telefone para parear sem dígitos: {telefone:?}"
        )));
    }
    Ok(PairCodeOptions {
        phone_number: digitos,
        show_push_notification: true,
        platform_id: Some(CompanionWebClientType::Chrome),
        ..PairCodeOptions::default()
    })
}

/// As coleções do contrato nos nomes do motor; coleção desconhecida não vai ao servidor.
fn colecoes_do_motor(colecoes: &[ColecaoAppState]) -> Result<Vec<WAPatchName>, ErroMotor> {
    colecoes
        .iter()
        .map(|colecao| match colecao {
            ColecaoAppState::CriticaBloqueio => Ok(WAPatchName::CriticalBlock),
            ColecaoAppState::CriticaDesbloqueioBaixa => Ok(WAPatchName::CriticalUnblockLow),
            ColecaoAppState::Regular => Ok(WAPatchName::Regular),
            ColecaoAppState::RegularAlta => Ok(WAPatchName::RegularHigh),
            ColecaoAppState::RegularBaixa => Ok(WAPatchName::RegularLow),
            ColecaoAppState::Outra(nome) => Err(ErroMotor::PedidoInvalido(format!(
                "coleção de app state desconhecida: {nome}"
            ))),
        })
        .collect()
}

/// O relatório da whatsapp-rust no formato do contrato, com cada coleção no mesmo grupo.
fn relatorio_do_motor(relatorio: &AppStateResyncReport) -> RelatorioSincronizacao {
    let colecoes = |nomes: &[WAPatchName]| {
        nomes
            .iter()
            .map(|nome| ColecaoAppState::do_nome(nome.as_str()))
            .collect()
    };
    RelatorioSincronizacao {
        sincronizadas: colecoes(&relatorio.synced),
        fatais: colecoes(&relatorio.fatal),
        repetiveis: colecoes(&relatorio.retryable),
        puladas: colecoes(&relatorio.skipped),
    }
}

/// A identidade da conta lida do cliente a cada lote de histórico; sem o cliente, vazia.
fn fonte_identidade(cliente: Weak<Client>) -> FonteIdentidade {
    Box::new(move || {
        cliente
            .upgrade()
            .map(|cliente| Identidade {
                telefone: cliente.pn().map(|jid| jid.to_non_ad()),
                lid: cliente.lid().map(|jid| jid.to_non_ad()),
            })
            .unwrap_or_default()
    })
}

/// A consulta da lista de bloqueio que o esvaziador dispara a cada conexão; sem o cliente (o
/// motor encerrou), a consulta falha em vez de devolver lista vazia.
fn consulta_bloqueio(cliente: Weak<Client>) -> ConsultaBloqueio {
    Box::new(move || {
        let cliente = cliente.clone();
        Box::pin(async move {
            match cliente.upgrade() {
                Some(cliente) => consultar_bloqueio(&cliente).await,
                None => Err(ErroMotor::Desconectado),
            }
        })
    })
}

/// O código recusado pelo motor (telefone inválido) vira [`ErroMotor::PedidoInvalido`]; a falha
/// do pedido segue o [`erro_iq`]. O texto da biblioteca ganha o `PREFIXO_ERRO_PAREAMENTO`; as
/// variantes sem texto (prazo, desconexão, recusa do servidor) ficam como vieram.
fn erro_pareamento(erro: PairError) -> ErroMotor {
    match erro {
        PairError::PairCode(erro) => {
            ErroMotor::PedidoInvalido(format!("{PREFIXO_ERRO_PAREAMENTO}{erro}"))
        }
        PairError::RequestFailed(erro) => match erro_iq(erro) {
            ErroMotor::Motor(texto) => {
                ErroMotor::Motor(format!("{PREFIXO_ERRO_PAREAMENTO}{texto}"))
            }
            tipado => tipado,
        },
        outro => ErroMotor::Motor(format!("{PREFIXO_ERRO_PAREAMENTO}{outro}")),
    }
}

/// O resultado do logout já pedido. A queda da conexão no meio não vira [`ErroMotor::Desconectado`]:
/// esse erro diz que nada foi pedido, e aqui o logout já encerrou o motor.
fn resultado_logout(saida: DeregistrationOutcome) -> Result<(), ErroMotor> {
    match saida {
        DeregistrationOutcome::Confirmed => Ok(()),
        DeregistrationOutcome::Failed { source } => match erro_iq(source) {
            ErroMotor::Desconectado => Err(ErroMotor::Motor(
                "a conexão caiu durante o logout".to_owned(),
            )),
            outro => Err(outro),
        },
        outro => Err(ErroMotor::Motor(format!("logout não pedido: {outro:?}"))),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use wacore_binary::Jid;
    use waproto::whatsapp as wa;
    use whatsapp_rust::pair_code::{CompanionWebClientType, PairCodeError, PairError};
    use whatsapp_rust::wacore::pair_code::resolve_companion_platform;
    use whatsapp_rust::wacore::store::DeviceCommand;
    use whatsapp_rust::wacore::types::lid_pn::LearningSource;
    use whatsapp_rust::{
        AppStateError, AppStateResyncReport, DeregistrationOutcome, IqError, PresencePolicy,
        WAPatchName,
    };

    use zap_motor_contrato::{
        CategoriaPrivacidade, ColecaoAppState, ErroGravacao, ErroMotor, GravadorDuravel,
        MensagemRecebida, ModoRessincronizacao, Motor, ParLidTelefone, RelatorioSincronizacao,
        async_trait,
    };

    use super::{
        MotorWhatsApp, erro_app_state, erro_iq, erro_pareamento, opcoes_pareamento,
        relatorio_do_motor, resultado_logout,
    };
    use crate::esvaziador::tests::ReceptorGravado;

    /// Teto das esperas: só estoura se o código travar.
    const TETO: Duration = Duration::from_secs(10);

    struct GravadorNulo;

    #[async_trait]
    impl GravadorDuravel for GravadorNulo {
        async fn gravar_lote(&self, _lote: &[MensagemRecebida]) -> Result<(), ErroGravacao> {
            Ok(())
        }
    }

    /// Motor montado sobre uma sessão nova, sem conectar.
    async fn motor_sem_rede(pasta: &std::path::Path) -> MotorWhatsApp {
        let (motor, _bot) = MotorWhatsApp::montar(
            pasta,
            &[0x24; 32],
            Arc::new(GravadorNulo),
            Arc::new(ReceptorGravado::default()),
        )
        .await
        .expect("montou o motor");
        motor
    }

    #[tokio::test]
    async fn motor_se_apresenta_como_zappessoal_no_chrome_do_linux() {
        let pasta = tempfile::tempdir().expect("pasta temporária");
        let motor = motor_sem_rede(pasta.path()).await;

        let aparelho = motor.cliente.persistence_manager().get_device_snapshot();
        let props = &aparelho.device_props;
        let versao = props.version.as_option().expect("versão das device props");
        let opcoes = opcoes_pareamento("5511988887777").expect("telefone válido");

        assert_eq!(props.os.as_deref(), Some("zapPessoal"));
        assert_eq!(
            (versao.primary, versao.secondary, versao.tertiary),
            (Some(1), Some(0), Some(0))
        );
        assert_eq!(opcoes.phone_number, "5511988887777");
        assert!(opcoes.show_push_notification);
        assert_eq!(
            resolve_companion_platform(&opcoes, props),
            (CompanionWebClientType::Chrome, "Chrome (Linux)".to_owned())
        );
        motor.encerrar().await;
    }

    #[tokio::test]
    async fn motor_pede_o_historico_com_a_cota_e_as_miniaturas_do_whatsmeow() {
        let pasta = tempfile::tempdir().expect("pasta temporária");
        let motor = motor_sem_rede(pasta.path()).await;

        let aparelho = motor.cliente.persistence_manager().get_device_snapshot();
        let props = &aparelho.device_props;
        let sync = props
            .history_sync_config
            .as_option()
            .expect("config de histórico das device props");

        assert_eq!(props.require_full_sync, Some(false));
        assert_eq!(sync.storage_quota_mb, Some(10240));
        assert_eq!(sync.thumbnail_sync_days_limit, Some(60));
        assert_eq!(sync.inline_initial_payload_in_e2_ee_msg, Some(true));
        motor.encerrar().await;
    }

    #[tokio::test]
    async fn motor_sem_pareamento_nao_tem_conta_nem_conexao() {
        let pasta = tempfile::tempdir().expect("pasta temporária");
        let motor = motor_sem_rede(pasta.path()).await;

        assert!(!motor.conectado());
        assert_eq!(motor.eu(), None);
        assert_eq!(motor.meu_lid(), None);
        assert!(!motor.gerar_id_mensagem().is_empty());
        motor.encerrar().await;
    }

    #[tokio::test]
    async fn desconectar_por_referencia_pode_repetir_antes_do_encerrar() {
        // O `zap serve` desconecta pelo `&self`: o motor fica compartilhado pelo serviço até o fim.
        let pasta = tempfile::tempdir().expect("pasta temporária");
        let motor = motor_sem_rede(pasta.path()).await;

        tokio::time::timeout(TETO, motor.desconectar())
            .await
            .expect("primeira desconexão");
        tokio::time::timeout(TETO, motor.desconectar())
            .await
            .expect("segunda desconexão não faz nada");
        assert!(!motor.conectado());
        motor.encerrar().await;
    }

    #[tokio::test]
    async fn telefone_sem_digitos_e_recusado_sem_ir_a_rede() {
        let pasta = tempfile::tempdir().expect("pasta temporária");
        let motor = motor_sem_rede(pasta.path()).await;

        let sem_digitos = motor.parear_por_codigo("+() -").await;
        let vazio = motor.parear_por_codigo("").await;

        assert!(matches!(sem_digitos, Err(ErroMotor::PedidoInvalido(_))));
        assert!(matches!(vazio, Err(ErroMotor::PedidoInvalido(_))));
        motor.encerrar().await;
    }

    #[test]
    fn telefone_formatado_vai_ao_motor_so_com_os_digitos() {
        let opcoes = opcoes_pareamento("+55 62 99999-9999").expect("telefone com dígitos");

        assert_eq!(opcoes.phone_number, "5562999999999");
    }

    #[tokio::test]
    async fn sessao_sem_pareamento_nao_inicia_pareado_nem_conecta() {
        let pasta = tempfile::tempdir().expect("pasta temporária");

        let resultado = MotorWhatsApp::iniciar_pareado(
            pasta.path(),
            &[0x24; 32],
            Arc::new(GravadorNulo),
            Arc::new(ReceptorGravado::default()),
        )
        .await;

        assert!(
            matches!(resultado, Err(crate::ErroInicio::SemSessao)),
            "a sessão nova não está pareada: {:?}",
            resultado.as_ref().map(|_| "motor aberto")
        );
    }

    #[tokio::test]
    async fn conta_ja_pareada_recusa_o_pareamento_com_o_texto_do_go() {
        let pasta = tempfile::tempdir().expect("pasta temporária");
        let motor = motor_sem_rede(pasta.path()).await;
        motor
            .cliente
            .persistence_manager()
            .process_command(DeviceCommand::SetId(Some(Jid::pn_device(
                "5511900000009",
                7,
            ))))
            .await;

        let resultado = motor.parear_por_codigo("5511900000009").await;

        assert_eq!(
            resultado,
            Err(ErroMotor::PedidoInvalido(
                "já existe sessão; apague o sessao.db da pasta de dados para parear de novo"
                    .to_owned()
            ))
        );
        assert_eq!(motor.eu(), Some(Jid::pn("5511900000009")));
        motor.encerrar().await;
    }

    #[test]
    fn erro_da_biblioteca_no_pareamento_leva_o_prefixo_do_go() {
        assert_eq!(
            erro_pareamento(PairError::PairCode(PairCodeError::PhoneNumberTooShort)),
            ErroMotor::PedidoInvalido(
                "gerando código de pareamento: phone number is too short (must be at least 7 digits)"
                    .to_owned()
            )
        );
        assert_eq!(
            erro_pareamento(PairError::RequestFailed(IqError::Timeout)),
            ErroMotor::PrazoEsgotado
        );
    }

    #[tokio::test]
    async fn colecao_desconhecida_e_recusada_sem_ir_a_rede() {
        let pasta = tempfile::tempdir().expect("pasta temporária");
        let motor = motor_sem_rede(pasta.path()).await;

        let resultado = motor
            .ressincronizar_app_state(
                &[
                    ColecaoAppState::Regular,
                    ColecaoAppState::Outra("nova".to_owned()),
                ],
                ModoRessincronizacao::Incremental,
            )
            .await;

        assert!(matches!(resultado, Err(ErroMotor::PedidoInvalido(_))));
        motor.encerrar().await;
    }

    #[tokio::test]
    async fn pedido_sem_conexao_volta_desconectado_sem_travar() {
        let pasta = tempfile::tempdir().expect("pasta temporária");
        let motor = motor_sem_rede(pasta.path()).await;

        let resultado = tokio::time::timeout(TETO, motor.lista_de_bloqueio())
            .await
            .expect("a consulta sem conexão travou");

        assert_eq!(resultado, Err(ErroMotor::Desconectado));
        motor.encerrar().await;
    }

    #[tokio::test]
    async fn motor_deixa_a_presenca_global_com_o_servico() {
        let pasta = tempfile::tempdir().expect("pasta temporária");
        let motor = motor_sem_rede(pasta.path()).await;

        assert_eq!(motor.cliente.presence_policy(), PresencePolicy::Manual);
        motor.encerrar().await;
    }

    #[tokio::test]
    async fn par_lid_acha_o_par_pelos_dois_lados() {
        let pasta = tempfile::tempdir().expect("pasta temporária");
        let motor = motor_sem_rede(pasta.path()).await;
        motor
            .cliente
            .add_lid_pn_mapping("100000000000001", "5562900000001", LearningSource::Usync)
            .await
            .expect("par gravado");
        let par = ParLidTelefone {
            lid: Jid::lid("100000000000001"),
            telefone: Jid::pn("5562900000001"),
        };

        let pelo_telefone = motor.par_lid(&Jid::pn("5562900000001")).await;
        let pelo_lid = motor.par_lid(&Jid::lid("100000000000001")).await;
        let desconhecido = motor.par_lid(&Jid::pn("5562900000099")).await;

        assert_eq!(pelo_telefone, Ok(Some(par.clone())));
        assert_eq!(pelo_lid, Ok(Some(par)));
        assert_eq!(desconhecido, Ok(None));
        motor.encerrar().await;
    }

    #[tokio::test]
    async fn privacidade_com_valor_que_a_categoria_nao_aceita_nao_vai_a_rede() {
        let pasta = tempfile::tempdir().expect("pasta temporária");
        let motor = motor_sem_rede(pasta.path()).await;

        let resultado = motor
            .definir_privacidade(&CategoriaPrivacidade::ConfirmacaoLeitura, "contacts")
            .await;

        assert!(
            matches!(resultado, Err(ErroMotor::PedidoInvalido(_))),
            "{resultado:?}"
        );
        motor.encerrar().await;
    }

    #[tokio::test]
    async fn enquete_montada_pelo_motor_tem_segredo_novo_de_32_bytes() {
        let pasta = tempfile::tempdir().expect("pasta temporária");
        let motor = motor_sem_rede(pasta.path()).await;
        let opcoes = ["Sim".to_owned(), "Não".to_owned()];

        let primeira = motor
            .montar_enquete("Almoço?", &opcoes, 1)
            .expect("enquete");
        let segunda = motor
            .montar_enquete("Almoço?", &opcoes, 1)
            .expect("enquete");

        let segredo = |mensagem: &wa::Message| {
            mensagem
                .message_context_info
                .as_option()
                .and_then(|contexto| contexto.message_secret.clone())
                .expect("segredo da enquete")
        };
        assert_eq!(segredo(&primeira).len(), 32);
        assert_ne!(segredo(&primeira), segredo(&segunda));
        motor.encerrar().await;
    }

    #[tokio::test]
    async fn encerrar_fecha_a_fila_de_eventos() {
        let pasta = tempfile::tempdir().expect("pasta temporária");
        let motor = motor_sem_rede(pasta.path()).await;

        tokio::time::timeout(TETO, motor.encerrar())
            .await
            .expect("o encerramento travou");
    }

    #[test]
    fn relatorio_do_motor_mantem_cada_colecao_no_seu_grupo() {
        let mut relatorio = AppStateResyncReport::default();
        relatorio.synced = vec![WAPatchName::Regular, WAPatchName::RegularHigh];
        relatorio.fatal = vec![WAPatchName::CriticalBlock];
        relatorio.retryable = vec![WAPatchName::RegularLow];
        relatorio.skipped = vec![WAPatchName::CriticalUnblockLow];

        assert_eq!(
            relatorio_do_motor(&relatorio),
            RelatorioSincronizacao {
                sincronizadas: vec![ColecaoAppState::Regular, ColecaoAppState::RegularAlta],
                fatais: vec![ColecaoAppState::CriticaBloqueio],
                repetiveis: vec![ColecaoAppState::RegularBaixa],
                puladas: vec![ColecaoAppState::CriticaDesbloqueioBaixa],
            }
        );
    }

    /// O logout já pedido nunca volta como "nada foi pedido": a conexão que cai no meio é falha do
    /// logout, e a sessão daqui não serve mais.
    #[test]
    fn logout_que_perde_a_conexao_no_meio_nao_vira_desconectado() {
        assert_eq!(resultado_logout(DeregistrationOutcome::Confirmed), Ok(()));
        assert!(matches!(
            resultado_logout(DeregistrationOutcome::Failed {
                source: IqError::NotConnected
            }),
            Err(ErroMotor::Motor(_))
        ));
        assert_eq!(
            resultado_logout(DeregistrationOutcome::Failed {
                source: IqError::Timeout
            }),
            Err(ErroMotor::PrazoEsgotado)
        );
    }

    #[test]
    fn erros_do_motor_viram_erros_do_contrato() {
        assert_eq!(erro_iq(IqError::Timeout), ErroMotor::PrazoEsgotado);
        assert_eq!(erro_iq(IqError::NotConnected), ErroMotor::Desconectado);
        assert_eq!(
            erro_app_state(AppStateError::InvalidRequest("ruim".to_owned())),
            ErroMotor::PedidoInvalido("ruim".to_owned())
        );
        assert_eq!(
            erro_app_state(AppStateError::NotConnected),
            ErroMotor::Desconectado
        );
        assert_eq!(
            erro_app_state(AppStateError::StaleConnection),
            ErroMotor::Desconectado
        );
    }
}
