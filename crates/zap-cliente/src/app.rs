//! Estado da janela principal, eventos do `zap serve` e ações que falam com a API.
//! A apresentação fica em `telas/`.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AppContext as _, Context, Entity, Image, ImageFormat, KeyBinding, ListAlignment, ListState,
    Pixels, Point, RenderImage, SharedString, Subscription, Task, Window, WindowAppearance,
    actions, px,
};
use jiff::{Timestamp, tz::TimeZone};
use serde_json::json;

use zap_api::{
    Contato, EstadoConexao, Evento, EventoPresenca, EventoRecibo, InfoContato, InfoGrupo,
    ListaBusca, ListaContatos, ListaConversas, ListaMensagens, ResultadoBusca,
};
use zap_regras::contas::{self, Local};
use zap_sock::EnvioMidia;

use crate::api::{Conversa, Mensagem, Resultado, Sessao, codificar};
use crate::config::Config;
use crate::eventos::{Escuta, Fluxo};
use crate::midia::audio::Audio;
use crate::modelo::baixa::Baixa;
use crate::modelo::interacao::EstadoInteracao;
use crate::modelo::lista::{Filtro, casa_busca};
use crate::modelo::mensagens::{self, Linha};
use crate::modelo::visor::Enquadramento;
use crate::telas::video::Tocador;
use crate::tema::{Aparencia, Tema};
use crate::ui::campo::{CampoTexto, EventoCampo};
use crate::ui::icone::Icone;

actions!(
    zap,
    [
        FecharTudo,
        NovaConversa,
        Pesquisar,
        PesquisarNaConversa,
        ProximaConversa,
        ConversaAnterior,
        MarcarNaoLida,
        Silenciar,
        ArquivarConversa,
        FixarConversa,
        NovoGrupo,
        AbrirConfiguracoes,
        AbrirPerfil,
        PainelEmoji,
        InfoConversa,
        AbrirAnexos,
        GravarVoz,
        EditarUltima,
    ]
);

pub(crate) fn atalhos() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("escape", FecharTudo, Some("Zap")),
        KeyBinding::new("ctrl-c", crate::ui::campo::Copiar, Some("Zap")),
        KeyBinding::new("ctrl-alt-n", NovaConversa, None),
        KeyBinding::new("ctrl-alt-/", Pesquisar, None),
        KeyBinding::new("ctrl-shift-f", PesquisarNaConversa, None),
        KeyBinding::new("ctrl-alt-shift-]", ProximaConversa, None),
        KeyBinding::new("ctrl-alt-shift-[", ConversaAnterior, None),
        KeyBinding::new("ctrl-tab", ProximaConversa, None),
        KeyBinding::new("ctrl-shift-tab", ConversaAnterior, None),
        KeyBinding::new("ctrl-alt-shift-u", MarcarNaoLida, None),
        KeyBinding::new("ctrl-alt-shift-m", Silenciar, None),
        KeyBinding::new("ctrl-alt-shift-e", ArquivarConversa, None),
        KeyBinding::new("ctrl-alt-shift-p", FixarConversa, None),
        KeyBinding::new("ctrl-alt-shift-n", NovoGrupo, None),
        KeyBinding::new("ctrl-alt-,", AbrirConfiguracoes, None),
        KeyBinding::new("ctrl-alt-p", AbrirPerfil, None),
        KeyBinding::new("ctrl-alt-e", PainelEmoji, None),
        KeyBinding::new("alt-i", InfoConversa, None),
        KeyBinding::new("alt-a", AbrirAnexos, None),
        KeyBinding::new("ctrl-alt-shift-r", GravarVoz, None),
        KeyBinding::new("ctrl-up", EditarUltima, Some("Campo")),
    ]
}

/// O que ocupa o painel lateral (lev. §1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lateral {
    Conversas,
    Arquivadas,
    NovaConversa,
    NovoGrupo,
    NovoGrupoNome,
    Favoritas,
    Status,
    Canais,
    Comunidades,
    Ligacoes,
    Configuracoes(SubConfig),
}

impl Lateral {
    /// Para onde a seta de voltar (e o Esc) leva.
    pub(crate) fn mae(self) -> Lateral {
        match self {
            Lateral::Configuracoes(SubConfig::Agendamento) => {
                Lateral::Configuracoes(SubConfig::Agendadas)
            }
            Lateral::Configuracoes(s) if s != SubConfig::Raiz => {
                Lateral::Configuracoes(SubConfig::Raiz)
            }
            Lateral::NovoGrupoNome => Lateral::NovoGrupo,
            Lateral::NovoGrupo => Lateral::NovaConversa,
            _ => Lateral::Conversas,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SubConfig {
    Raiz,
    Perfil,
    Privacidade,
    Conversas,
    Notificacoes,
    Armazenamento,
    Agendadas,
    /// Criar ou editar um agendamento (o formulário fica em `Zap::form_agendamento`).
    Agendamento,
    /// A conexão do agente, quem pode pedir e os envios (só numa conta de agente).
    Agente,
    /// As conversas permitidas da conta aberta.
    Automacao,
    Ajuda,
}

/// Painel à direita da conversa (lev. §5).
#[derive(Clone)]
pub(crate) enum Painel {
    Dados,
    Pesquisa,
    Midias(&'static str),
    DadosMensagem(Box<Mensagem>),
    /// Votos da enquete, por opção.
    Votos(Box<Mensagem>),
}

pub(crate) type Acao = Rc<dyn Fn(&mut Zap, &mut Window, &mut Context<Zap>)>;
/// Ação que recebe o texto digitado num diálogo de uma linha.
pub(crate) type AcaoTexto = Rc<dyn Fn(&mut Zap, String, &mut Window, &mut Context<Zap>)>;

pub(crate) struct ItemMenu {
    pub rotulo: SharedString,
    pub icone: Option<Icone>,
    pub acao: Acao,
    pub perigo: bool,
    pub separador: bool,
}

impl ItemMenu {
    pub(crate) fn new(
        rotulo: impl Into<SharedString>,
        acao: impl Fn(&mut Zap, &mut Window, &mut Context<Zap>) + 'static,
    ) -> Self {
        Self {
            rotulo: rotulo.into(),
            icone: None,
            acao: Rc::new(acao),
            perigo: false,
            separador: false,
        }
    }

    pub(crate) fn icone(mut self, i: Icone) -> Self {
        self.icone = Some(i);
        self
    }

    pub(crate) fn perigo(mut self) -> Self {
        self.perigo = true;
        self
    }

    pub(crate) fn separado(mut self) -> Self {
        self.separador = true;
        self
    }
}

pub(crate) struct Menu {
    pub posicao: Point<Pixels>,
    pub itens: Vec<ItemMenu>,
    /// Barra de reações acima do menu (menu de mensagem).
    pub reacoes: Option<Mensagem>,
}

pub(crate) enum Dialogo {
    /// Só informa: um botão de OK.
    Aviso {
        titulo: &'static str,
        texto: &'static str,
    },
    Confirmar {
        titulo: SharedString,
        texto: SharedString,
        botao: SharedString,
        perigo: bool,
        acao: Acao,
    },
    Editar {
        msg: Box<Mensagem>,
        campo: Entity<CampoTexto>,
    },
    Encaminhar {
        conversa: String,
        ids: Vec<String>,
        busca: Entity<CampoTexto>,
        /// O "Adicione uma mensagem", que vai depois do encaminhado.
        mensagem: Entity<CampoTexto>,
        escolhidos: Vec<String>,
    },
    Enquete {
        pergunta: Entity<CampoTexto>,
        opcoes: Vec<Entity<CampoTexto>>,
        multipla: bool,
    },
    Apagar {
        msgs: Vec<Mensagem>,
    },
    Silenciar {
        jid: String,
        opcao: usize,
    },
    Temporarias {
        jid: String,
        opcao: usize,
    },
    Atalhos,
    /// Escolha de uma configuração de privacidade (`telas::perfil::PRIVACIDADE[item]`).
    Privacidade {
        item: usize,
        /// `None` quando o valor atual não está entre as opções (ex.: contatos selecionados).
        opcao: Option<usize>,
    },
    EnviarArquivos {
        arquivos: Vec<Arquivo>,
        legenda: Entity<CampoTexto>,
        atual: usize,
    },
    EnviarContatos {
        busca: Entity<CampoTexto>,
        escolhidos: Vec<Contato>,
    },
    Texto {
        titulo: SharedString,
        campo: Entity<CampoTexto>,
        acao: AcaoTexto,
    },
    Convite {
        link: String,
        previa: Option<zap_api::PreviaConvite>,
        erro: Option<String>,
    },
    /// Lista de uma mensagem interativa ("Ver opções"): uma única escolha, sem desfazer.
    Opcoes {
        conversa: String,
        id: String,
        subtitulo: String,
        opcoes: Vec<zap_api::OpcaoInteracao>,
        marcada: Option<usize>,
    },
}

/// Arquivo escolhido para enviar (anexo, colagem ou arrasto).
#[derive(Clone)]
pub(crate) struct Arquivo {
    pub nome: String,
    pub mime: String,
    pub dados: Arc<Vec<u8>>,
    pub imagem: Option<Arc<Image>>,
}

pub(crate) struct Visualizador {
    pub itens: Vec<Mensagem>,
    pub atual: usize,
    pub enquadramento: Enquadramento,
    /// Tamanho da foto e da área dela no último desenho; `None` até a foto ser decodificada.
    pub medidas: Option<((f32, f32), (f32, f32))>,
    /// Onde o ponteiro estava no último passo do arrasto da foto.
    pub arrasto: Option<Point<Pixels>>,
    pub tela_cheia: bool,
}

/// A foto de perfil ampliada: de quem é, para o cabeçalho e para buscar a imagem.
#[derive(Clone)]
pub(crate) struct FotoAmpliada {
    pub jid: String,
    pub foto_id: String,
    pub nome: String,
    pub grupo: bool,
}

/// Seleção de texto com o mouse dentro de um balão.
pub(crate) struct SelecaoTexto {
    pub id: String,
    /// Texto visível do balão (sem o espaçador da hora) e a seleção nele.
    pub edicao: crate::modelo::edicao::Edicao,
    pub arrastando: bool,
    /// Disposição do texto no quadro do clique (posição do mouse para índice).
    pub layout: gpui::TextLayout,
}

impl SelecaoTexto {
    /// Texto selecionado; `None` quando a seleção está vazia (só um clique).
    pub(crate) fn selecionado(&self) -> Option<&str> {
        Some(self.edicao.selecionado()).filter(|s| !s.is_empty())
    }
}

/// Pedido de mensagens antigas ao celular, quando o histórico deste computador acabou.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DoCelular {
    Livre,
    /// O pedido saiu; a resposta chega pelo evento "antigas".
    Pedindo,
    /// A resposta chegou e a página está sendo lida do histórico.
    Recebendo,
    /// O celular respondeu sem nenhuma mensagem: a conversa começa ali.
    NoInicio,
}

/// Quanto esperar a resposta do celular a um pedido de mensagens antigas.
const PRAZO_DO_CELULAR: Duration = Duration::from_secs(30);

/// Se o topo da conversa mostra o pedido de mensagens mais antigas ao celular.
pub(crate) fn mostrar_pedido_ao_celular(
    jid: &str,
    tem_mensagens: bool,
    carregada: bool,
    mais_antigas: bool,
    estado: DoCelular,
) -> bool {
    tem_mensagens
        && !jid.ends_with("@newsletter")
        && carregada
        && !mais_antigas
        && estado != DoCelular::NoInicio
}

/// Linhas do topo da lista que uma página antiga substitui e quantas entram no lugar: a primeira
/// linha antiga é refeita (o dia pode ter mudado) e, com o pedido ao celular no topo, a seguinte
/// também (o pedido pode sumir ou ficar).
pub(crate) fn troca_no_topo(
    antes: usize,
    depois: usize,
    celular_no_topo: bool,
) -> (std::ops::Range<usize>, usize) {
    let velhas = (1 + usize::from(celular_no_topo)).min(antes);
    (0..velhas, (depois + velhas).saturating_sub(antes))
}

/// Conversa aberta.
pub(crate) struct Aberta {
    pub jid: String,
    pub mensagens: Vec<Mensagem>,
    pub linhas: Vec<Linha>,
    pub primeira_nao_lida: Option<usize>,
    pub lista: ListState,
    pub mais_antigas: bool,
    pub carregando: bool,
    pub carregada: bool,
    pub do_celular: DoCelular,
    /// Número do último pedido ao celular: o prazo só desfaz o pedido que o criou.
    pub pedido_celular: u64,
    pub presenca: Option<EventoPresenca>,
    /// Quem está digitando/gravando (em grupo, por autor), com a hora para expirar.
    pub digitando: HashMap<String, (String, Instant)>,
    pub grupo: Option<InfoGrupo>,
    pub contato: Option<InfoContato>,
    pub destaque: Option<String>,
}

impl Aberta {
    fn new(jid: String) -> Self {
        let lista = ListState::new(0, ListAlignment::Bottom, px(800.));
        lista.set_follow_mode(gpui::FollowMode::Tail);
        Self {
            jid,
            mensagens: Vec::new(),
            linhas: Vec::new(),
            primeira_nao_lida: None,
            lista,
            mais_antigas: true,
            carregando: false,
            carregada: false,
            do_celular: DoCelular::Livre,
            pedido_celular: 0,
            presenca: None,
            digitando: HashMap::new(),
            grupo: None,
            contato: None,
            destaque: None,
        }
    }

    pub(crate) fn indice_de(&self, id: &str) -> Option<usize> {
        self.mensagens.iter().position(|m| m.id == id)
    }

    pub(crate) fn linha_de(&self, id: &str) -> Option<usize> {
        // A citação de um álbum inteiro aponta para a mensagem que o junta, que não aparece.
        let i = self
            .indice_de(id)
            .or_else(|| self.mensagens.iter().position(|m| m.album == id))?;
        mensagens::linha_da_mensagem(&self.linhas, i)
    }
}

pub(crate) struct Zap {
    pub sessao: Arc<Sessao>,
    /// Os eventos em tempo real da conta; soltar a escuta encerra a conexão.
    escuta: Option<Escuta>,
    /// A conta desta janela e a pasta de dados de todas.
    pub local: Local,
    /// As outras contas deste computador, mostradas na barra da esquerda.
    pub outras_contas: Vec<crate::telas::contas::OutraConta>,
    /// Os nomes das contas de agente deste computador, lidos do `conta.toml` de cada uma junto
    /// com a lista das contas.
    pub contas_de_agente: Vec<String>,
    pub tema: Tema,
    pub config: Config,
    pub aparencia_sistema: Aparencia,
    pub fuso: TimeZone,
    pub estado: EstadoConexao,
    pub conversas: Vec<Conversa>,
    pub arquivadas: Vec<Conversa>,
    pub n_arquivadas: i64,
    pub filtro: Filtro,
    pub lateral: Lateral,
    pub busca: Entity<CampoTexto>,
    pub busca_contatos: Vec<Contato>,
    pub busca_mensagens: Vec<ResultadoBusca>,
    pub contatos: Vec<Contato>,
    pub novo_grupo: Vec<Contato>,
    pub nome_grupo: Entity<CampoTexto>,
    pub aberta: Option<Aberta>,
    pub compositor: Entity<CampoTexto>,
    pub rascunhos: HashMap<String, String>,
    pub resposta: Option<Mensagem>,
    pub painel: Option<Painel>,
    pub painel_busca: Entity<CampoTexto>,
    pub painel_achados: Vec<ResultadoBusca>,
    pub painel_midias: Vec<Mensagem>,
    pub menu: Option<Menu>,
    pub dialogo: Option<Dialogo>,
    pub visualizador: Option<Visualizador>,
    /// Foto do contato ou do grupo ampliada (clique na foto de "Dados do contato").
    pub foto_ampliada: Option<FotoAmpliada>,
    /// O vídeo aberto no visualizador ou no status.
    pub video: Option<Tocador>,
    /// O PDF aberto no visualizador.
    pub pdf: Option<crate::telas::pdf::LeitorPdf>,
    /// GIFs tocando nos balões, pela [`chave_midia`].
    pub gifs: HashMap<String, Tocador>,
    /// A janela foi posta em tela cheia pelo vídeo.
    pub tela_cheia: bool,
    /// Som dos vídeos desligado; vale para os próximos.
    pub mudo: bool,
    /// Mensagem que espera a reação escolhida no painel de emojis.
    pub reagindo: Option<Mensagem>,
    pub emoji: bool,
    pub emoji_busca: Entity<CampoTexto>,
    pub emoji_rolagem: gpui::UniformListScrollHandle,
    pub anexos: bool,
    pub selecao: Option<HashSet<String>>,
    /// A seleção começou pelo "Encaminhar" do menu: a barra só oferece encaminhar.
    pub encaminhando: bool,
    pub sugestoes_mencao: crate::modelo::mencao::Sugestoes,
    pub aviso: Option<(String, Instant)>,
    pub imagens: HashMap<String, Option<Arc<Image>>>,
    pub favoritas: Vec<Mensagem>,
    pub audio: Audio,
    pub focada: bool,
    pub ultimo_digitando: Option<Instant>,
    pub armazenamento: Option<zap_api::Armazenamento>,
    pub agendamentos: Vec<zap_api::Agendamento>,
    pub perfil: Option<zap_api::Perfil>,
    pub privacidade: Option<zap_api::Privacidade>,
    pub status: Vec<zap_api::StatusContato>,
    /// Status aberto no visualizador: (contato, item).
    pub status_visto: Option<(usize, usize)>,
    pub canais: Vec<Conversa>,
    /// Recibos por participante da mensagem em "Dados da mensagem": (id, recibos).
    pub recibos: Option<(String, Vec<zap_api::Recibo>)>,
    /// Contador dos pedidos de mensagens antigas ao celular (vale entre conversas reabertas).
    pub pedidos_celular: u64,
    /// Texto selecionado com o mouse num balão (Ctrl+C copia).
    pub selecao_texto: Option<SelecaoTexto>,
    /// Configurações > Agente, enquanto aberta.
    pub tela_agente: Option<crate::telas::agente::TelaAgente>,
    /// Configurações > Conversas permitidas, enquanto aberta.
    pub tela_automacao: Option<crate::telas::automacao::TelaAutomacao>,
    /// Formulário de agendamento (criar ou editar).
    pub form_agendamento: Option<crate::telas::agendamento::FormAgendamento>,
    /// Painel flutuante dos grupos de uma comunidade.
    pub comunidade: Option<crate::telas::comunidade::PainelComunidade>,
    /// Menu das mensagens interativas, por `conversa/id`.
    pub interacoes: HashMap<String, EstadoInteracao>,
    /// Download de mídia em andamento ou com problema, por `conversa/id`.
    pub baixas: HashMap<String, Baixa>,
    /// Os downloads em andamento; soltar a tarefa descarta o arquivo que ainda vier.
    baixando: HashMap<String, Task<()>>,
    /// Miniaturas desfocadas do lugar da foto ou do vídeo ainda não baixado.
    pub desfocadas: HashMap<String, Option<Arc<RenderImage>>>,
    /// Nome ou descrição do grupo em edição no painel de dados.
    pub edicao_grupo: Option<crate::telas::painel::EdicaoGrupo>,
    /// A chamada da conta, pelo evento `chamada`.
    pub chamada: Option<crate::modelo::chamada::ChamadaAtual>,
    /// Conta os eventos `chamada`: a leitura do `/status` feita antes de um deles não vale.
    pub versao_chamada: u64,
    /// Redesenha a cada segundo enquanto o relógio da chamada corre.
    pub relogio_chamada: Option<Task<()>>,
    /// O vídeo da chamada de vídeo em andamento: a conexão, a câmera e os quadros.
    pub video_chamada: Option<crate::telas::chamada::VideoNaJanela>,
    /// Na ligação de vídeo que toca, atende com a câmera ligada.
    pub camera_ao_atender: bool,
    /// O menu "Mais opções" do painel da chamada está aberto.
    pub menu_chamada: bool,
    /// O mouse está sobre o painel da chamada: mostra o nome e o tempo por cima do vídeo.
    pub hover_chamada: bool,
    /// A transcrição de uma ligação, aberta por cima da conversa.
    pub transcricao: Option<crate::telas::chamada::TelaTranscricao>,
    /// Tela de conexão da conta, mostrada enquanto `estado.pareamento` existe.
    pub conexao: crate::telas::conexao::TelaConexao,
    /// Foco da raiz: sem ele os atalhos do contexto `Zap` (Esc, Ctrl+N...) não chegam.
    pub foco: gpui::FocusHandle,
    pub assinaturas: Vec<Subscription>,
}

impl Zap {
    pub(crate) fn new(sessao: Arc<Sessao>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let config = Config::carregar();
        let aparencia_sistema = aparencia_de(window.appearance());
        let tema = Tema::de(config.aparencia(aparencia_sistema));
        let busca =
            cx.new(|cx| CampoTexto::new("Pesquisar ou começar uma nova conversa", false, cx));
        let compositor = cx.new(|cx| {
            let mut c = CampoTexto::new("Digite uma mensagem", true, cx)
                .com_realce(crate::telas::compositor::realces);
            c.enter_confirma = config.enter_envia;
            c
        });
        let painel_busca = cx.new(|cx| CampoTexto::new("Pesquisar...", false, cx));
        let emoji_busca = cx.new(|cx| CampoTexto::new("Pesquisar emoji", false, cx));
        let nome_grupo = cx.new(|cx| CampoTexto::new("Nome do grupo", false, cx));
        let mut assinaturas = vec![
            cx.subscribe_in(&busca, window, Self::ao_buscar),
            cx.subscribe_in(&compositor, window, Self::ao_compor),
            cx.subscribe_in(&painel_busca, window, Self::ao_buscar_na_conversa),
            cx.subscribe_in(&emoji_busca, window, |zap, _, e, _, cx| match e {
                EventoCampo::Mudou => cx.notify(),
                EventoCampo::Cancelar => zap.fechar_camada(cx),
                _ => {}
            }),
            cx.subscribe_in(&nome_grupo, window, |zap, _, e, w, cx| match e {
                EventoCampo::Confirmar => zap.criar_grupo(w, cx),
                EventoCampo::Cancelar => zap.fechar_camada(cx),
                _ => {}
            }),
        ];
        assinaturas.push(cx.observe_window_appearance(window, |zap, window, cx| {
            zap.aparencia_sistema = aparencia_de(window.appearance());
            zap.aplicar_tema(cx);
        }));
        assinaturas.push(cx.observe_window_activation(window, |zap, window, cx| {
            zap.focada = window.is_window_active();
            zap.informar_foco(cx);
            if zap.focada {
                zap.marcar_lida_se_focada(cx);
                zap.atualizar_contas(cx);
            }
        }));
        let local = Local::do_socket(sessao.socket());
        let local_nome = local.nome.clone();
        // A janela pode ter trocado de conta: o título acompanha a conta mostrada.
        window.set_window_title(&contas::titulo_janela(&local.nome));
        let mut zap = Self {
            local,
            escuta: None,
            outras_contas: Vec::new(),
            contas_de_agente: Vec::new(),
            sessao,
            tema,
            config,
            aparencia_sistema,
            fuso: TimeZone::system(),
            estado: EstadoConexao::default(),
            conversas: Vec::new(),
            arquivadas: Vec::new(),
            n_arquivadas: 0,
            filtro: Filtro::Tudo,
            lateral: Lateral::Conversas,
            busca,
            busca_contatos: Vec::new(),
            busca_mensagens: Vec::new(),
            contatos: Vec::new(),
            novo_grupo: Vec::new(),
            nome_grupo,
            aberta: None,
            compositor,
            rascunhos: crate::telas::contas::retomar_rascunhos(&local_nome, cx),
            resposta: None,
            painel: None,
            painel_busca,
            painel_achados: Vec::new(),
            painel_midias: Vec::new(),
            menu: None,
            dialogo: None,
            visualizador: None,
            pdf: None,
            foto_ampliada: None,
            video: None,
            gifs: HashMap::new(),
            tela_cheia: false,
            mudo: false,
            reagindo: None,
            emoji: false,
            emoji_busca,
            emoji_rolagem: gpui::UniformListScrollHandle::new(),
            anexos: false,
            selecao: None,
            encaminhando: false,
            sugestoes_mencao: crate::modelo::mencao::Sugestoes::default(),
            aviso: None,
            imagens: HashMap::new(),
            favoritas: Vec::new(),
            audio: Audio::default(),
            focada: window.is_window_active(),
            ultimo_digitando: None,
            armazenamento: None,
            agendamentos: Vec::new(),
            perfil: None,
            privacidade: None,
            status: Vec::new(),
            status_visto: None,
            canais: Vec::new(),
            recibos: None,
            pedidos_celular: 0,
            selecao_texto: None,
            tela_agente: None,
            tela_automacao: None,
            form_agendamento: None,
            comunidade: None,
            interacoes: HashMap::new(),
            baixas: HashMap::new(),
            baixando: HashMap::new(),
            desfocadas: HashMap::new(),
            edicao_grupo: None,
            chamada: None,
            versao_chamada: 0,
            relogio_chamada: None,
            video_chamada: None,
            camera_ao_atender: true,
            menu_chamada: false,
            hover_chamada: false,
            transcricao: None,
            conexao: crate::telas::conexao::TelaConexao::nova(window, cx),
            foco: cx.focus_handle(),
            assinaturas,
        };
        zap.recarregar(cx);
        zap.ouvir_eventos(cx);
        zap.atualizar_contas(cx);
        // Na troca de conta a janela já está ativa e a ativação não chega: o serviço da conta
        // que entra só sabe do foco por aqui.
        zap.informar_foco(cx);
        zap
    }

    /// A janela é da conta principal, a que tem a agenda de todas as contas.
    pub(crate) fn conta_pessoal(&self) -> bool {
        self.local.nome == contas::PESSOAL
    }

    /// A janela é de uma conta de agente: tem a tela "Agente" e não tem a agenda.
    pub(crate) fn conta_de_agente(&self) -> bool {
        self.contas_de_agente.contains(&self.local.nome)
    }

    pub(crate) fn aplicar_tema(&mut self, cx: &mut Context<Self>) {
        self.tema = Tema::de(self.config.aparencia(self.aparencia_sistema));
        cx.notify();
    }

    // ---------- Chamadas à API ----------

    /// Roda `f` fora da thread da interface e entrega o resultado em `depois`.
    pub(crate) fn chamar<T: Send + 'static>(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&Sessao) -> Resultado<T> + Send + 'static,
        depois: impl FnOnce(&mut Zap, Resultado<T>, &mut Context<Zap>) + 'static,
    ) {
        self.chamar_cancelavel(cx, f, depois).detach();
    }

    /// Como [`Zap::chamar`], mas soltar a tarefa deixa a resposta sem efeito.
    fn chamar_cancelavel<T: Send + 'static>(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&Sessao) -> Resultado<T> + Send + 'static,
        depois: impl FnOnce(&mut Zap, Resultado<T>, &mut Context<Zap>) + 'static,
    ) -> Task<()> {
        let sessao = self.sessao.clone();
        cx.spawn(async move |this, cx| {
            let r = cx.background_spawn(async move { f(&sessao) }).await;
            this.update(cx, |zap, cx| {
                depois(zap, r, cx);
                cx.notify();
            })
            .ok();
        })
    }

    /// `POST` de ação simples; a falha vira aviso.
    pub(crate) fn acao(&self, rota: String, corpo: serde_json::Value, cx: &mut Context<Self>) {
        self.chamar(
            cx,
            move |s| s.enviar::<serde_json::Value>(&rota, &corpo),
            |zap, r, cx| {
                if let Err(e) = r {
                    zap.avisar(e.to_string(), cx);
                }
            },
        );
    }

    pub(crate) fn avisar(&mut self, texto: impl Into<String>, cx: &mut Context<Self>) {
        let texto = texto.into();
        log::warn!("aviso: {texto}");
        self.aviso = Some((texto, Instant::now()));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            this.update(cx, |zap, cx| {
                if zap
                    .aviso
                    .as_ref()
                    .is_some_and(|(_, t)| t.elapsed() >= Duration::from_secs(5))
                {
                    zap.aviso = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn carregar_estado(&self, cx: &mut Context<Self>) {
        self.chamar(
            cx,
            |s| s.obter::<EstadoConexao>("/api/estado"),
            |zap, r, cx| {
                if let Ok(e) = r {
                    zap.estado = e;
                    zap.acompanhar_conexao(cx);
                    if zap.estado.pareamento.is_none() {
                        zap.carregar_chamada(cx);
                    }
                }
            },
        );
    }

    /// Relê o estado e, com a conta conectada, a lista e a conversa aberta; sem sessão o serviço
    /// só atende a conexão.
    fn recarregar(&self, cx: &mut Context<Self>) {
        self.chamar(
            cx,
            |s| s.obter::<EstadoConexao>("/api/estado"),
            |zap, r, cx| {
                if let Ok(e) = r {
                    zap.estado = e;
                }
                if zap.estado.pareamento.is_some() {
                    zap.acompanhar_conexao(cx);
                    return;
                }
                zap.carregar_conversas(cx);
                zap.carregar_chamada(cx);
                if let Some(jid) = zap.aberta.as_ref().map(|a| a.jid.clone()) {
                    zap.recarregar_mensagens(jid, cx);
                }
            },
        );
    }

    pub(crate) fn carregar_conversas(&self, cx: &mut Context<Self>) {
        self.chamar(
            cx,
            |s| s.obter::<ListaConversas>("/api/conversas"),
            |zap, r, cx| match r {
                Ok(l) => {
                    zap.conversas = l.conversas;
                    zap.n_arquivadas = l.arquivadas;
                }
                Err(e) => zap.avisar(format!("Não foi possível carregar as conversas: {e}"), cx),
            },
        );
        if self.lateral == Lateral::Arquivadas {
            self.carregar_arquivadas(cx);
        }
    }

    pub(crate) fn carregar_arquivadas(&self, cx: &mut Context<Self>) {
        self.chamar(
            cx,
            |s| s.obter::<ListaConversas>("/api/conversas?arquivadas=1"),
            |zap, r, _| {
                if let Ok(l) = r {
                    zap.arquivadas = l.conversas;
                }
            },
        );
    }

    pub(crate) fn carregar_contatos(&self, termo: String, cx: &mut Context<Self>) {
        self.chamar(
            cx,
            move |s| s.obter::<ListaContatos>(&format!("/api/contatos?q={}", codificar(&termo))),
            |zap, r, _| {
                if let Ok(l) = r {
                    zap.contatos = l.contatos;
                }
            },
        );
    }

    pub(crate) fn conversa(&self, jid: &str) -> Option<&Conversa> {
        self.conversas
            .iter()
            .chain(self.arquivadas.iter())
            .find(|c| c.jid == jid)
    }

    pub(crate) fn conversa_aberta(&self) -> Option<&Conversa> {
        self.aberta.as_ref().and_then(|a| self.conversa(&a.jid))
    }

    /// Conversas na ordem e no filtro da lista principal.
    pub(crate) fn visiveis(&self, cx: &gpui::App) -> Vec<Conversa> {
        let termo = self.busca.read(cx).texto().to_owned();
        let base = if self.lateral == Lateral::Arquivadas {
            &self.arquivadas
        } else {
            &self.conversas
        };
        base.iter()
            .filter(|c| self.filtro.aceita(c) && casa_busca(c, &termo))
            .cloned()
            .collect()
    }

    // ---------- Eventos em tempo real ----------

    fn ouvir_eventos(&mut self, cx: &mut Context<Self>) {
        let (tx, rx) = async_channel::unbounded::<Evento>();
        let mut fluxo = Fluxo::default();
        // A janela fechou: não há mais para quem escutar.
        self.escuta = Some(Escuta::iniciar(
            (*self.sessao).clone(),
            move |notificacao| {
                fluxo
                    .passo(notificacao)
                    .is_none_or(|e| tx.send_blocking(e).is_ok())
            },
        ));
        cx.spawn(async move |this, cx| {
            while let Ok(evento) = rx.recv().await {
                if this.update(cx, |zap, cx| zap.receber(evento, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn receber(&mut self, evento: Evento, cx: &mut Context<Self>) {
        match evento {
            Evento::Mensagem(m) => {
                self.receber_mensagem(*m, cx);
                self.carregar_conversas(cx);
            }
            Evento::Recibo(r) => self.receber_recibo(r, cx),
            Evento::Presenca(p) => self.receber_presenca(p, cx),
            Evento::Conversa(c) => {
                // Foto nova: a URL da foto leva o id; ao recarregar a lista, o id muda.
                if !c.jid.is_empty() {
                    self.imagens
                        .retain(|k, v| v.is_some() || !k.ends_with(&c.jid));
                }
                self.carregar_conversas(cx);
            }
            Evento::Recarregar => {
                self.recarregar(cx);
            }
            Evento::Antigas(c) => self.receber_antigas(&c.jid, cx),
            Evento::Anonimo(_) => self.carregar_estado(cx),
            Evento::Abrir(c) => {
                if !c.jid.is_empty() {
                    self.lateral = Lateral::Conversas;
                    self.abrir(c.jid, cx);
                }
            }
            Evento::Pareamento(p) => {
                self.estado.pareamento = Some(p);
                self.acompanhar_conexao(cx);
            }
            // Na conta recém-conectada, cada lote do histórico traz conversas novas.
            Evento::Automacao if self.estado.recebendo => self.carregar_conversas(cx),
            Evento::Chamada(c) => self.receber_chamada(&c, cx),
            Evento::Automacao | Evento::Politica | Evento::Foco(_) => {}
        }
        cx.notify();
    }

    fn receber_mensagem(&mut self, m: Mensagem, cx: &mut Context<Self>) {
        let recebida = !m.de_mim;
        let Some(aberta) = self.aberta.as_mut() else {
            return;
        };
        if aberta.jid != m.conversa {
            return;
        }
        if recebida {
            aberta.digitando.remove(&m.remetente);
            aberta.digitando.remove(&m.conversa);
        }
        let antes = aberta.linhas.clone();
        let nova = aberta.indice_de(&m.id).is_none();
        mensagens::inserir(&mut aberta.mensagens, m);
        self.remontar(cx);
        if let Some(a) = self.aberta.as_ref() {
            let depois = a.linhas.len();
            if nova {
                let de = mensagens::primeira_mudanca(&antes, &a.linhas);
                a.lista.splice(de..antes.len(), depois - de);
            } else {
                a.lista.reset(depois);
            }
        }
        if recebida {
            self.marcar_lida_se_focada(cx);
        }
    }

    fn receber_recibo(&mut self, r: EventoRecibo, _cx: &mut Context<Self>) {
        let Some(aberta) = self.aberta.as_mut() else {
            return;
        };
        if aberta.jid != r.conversa {
            return;
        }
        for m in aberta.mensagens.iter_mut() {
            if r.ids.contains(&m.id) {
                m.estado = r.estado.clone();
            }
        }
    }

    fn receber_presenca(&mut self, p: EventoPresenca, cx: &mut Context<Self>) {
        let Some(aberta) = self.aberta.as_mut() else {
            return;
        };
        if aberta.jid != p.jid {
            return;
        }
        match p.estado.as_str() {
            "digitando" | "gravando" => {
                let quem = if p.autor.is_empty() {
                    p.jid.clone()
                } else {
                    p.autor.clone()
                };
                aberta
                    .digitando
                    .insert(quem, (p.estado.clone(), Instant::now()));
                // O WhatsApp não manda "parou" quando o aparelho cai; expira em 25 s.
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_secs(26))
                        .await;
                    this.update(cx, |zap, cx| {
                        if let Some(a) = zap.aberta.as_mut() {
                            a.digitando
                                .retain(|_, (_, t)| t.elapsed() < Duration::from_secs(25));
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
            "parou" => {
                let quem = if p.autor.is_empty() { &p.jid } else { &p.autor };
                aberta.digitando.remove(quem);
            }
            _ => {
                aberta.digitando.clear();
                aberta.presenca = Some(p);
            }
        }
    }

    // ---------- Conversa aberta ----------

    pub(crate) fn remontar(&mut self, _cx: &mut Context<Self>) {
        let fuso = self.fuso.clone();
        if let Some(a) = self.aberta.as_mut() {
            a.linhas =
                mensagens::montar(&a.mensagens, a.primeira_nao_lida, Timestamp::now(), &fuso);
            if mostrar_pedido_ao_celular(
                &a.jid,
                !a.mensagens.is_empty(),
                a.carregada,
                a.mais_antigas,
                a.do_celular,
            ) {
                a.linhas.insert(0, Linha::DoCelular);
            }
        }
    }

    pub(crate) fn abrir(&mut self, jid: String, cx: &mut Context<Self>) {
        if self.aberta.as_ref().is_some_and(|a| a.jid == jid) {
            return;
        }
        self.guardar_rascunho(cx);
        self.menu = None;
        self.emoji = false;
        self.reagindo = None;
        self.anexos = false;
        self.selecao = None;
        self.selecao_texto = None;
        self.resposta = None;
        self.edicao_grupo = None;
        if matches!(
            self.painel,
            Some(Painel::DadosMensagem(_) | Painel::Votos(_) | Painel::Pesquisa)
        ) {
            self.painel = None;
        }
        self.aberta = Some(Aberta::new(jid.clone()));
        let rascunho = self.rascunhos.get(&jid).cloned().unwrap_or_default();
        self.compositor.update(cx, |c, cx| c.definir(&rascunho, cx));
        self.informar_foco(cx);
        self.recarregar_mensagens(jid.clone(), cx);
        self.acao(
            format!("/api/conversas/{}/abrir", codificar(&jid)),
            json!({}),
            cx,
        );
        self.carregar_detalhes(jid, cx);
        cx.notify();
    }

    fn recarregar_mensagens(&self, jid: String, cx: &mut Context<Self>) {
        let rota = format!("/api/conversas/{}/mensagens?limite=50", codificar(&jid));
        self.chamar(
            cx,
            move |s| s.obter::<ListaMensagens>(&rota),
            move |zap, r, cx| {
                let nao_lidas = zap.conversa(&jid).map_or(0, |c| c.nao_lidas as usize);
                let Some(a) = zap.aberta.as_mut().filter(|a| a.jid == jid) else {
                    return;
                };
                match r {
                    Ok(l) => {
                        a.mais_antigas = l.mensagens.len() == 50;
                        let mut ms = l.mensagens;
                        ms.reverse();
                        if !a.carregada {
                            a.primeira_nao_lida = mensagens::primeira_nao_lida(&ms, nao_lidas);
                        }
                        a.mensagens = ms;
                        a.carregada = true;
                        zap.remontar(cx);
                        if let Some(a) = zap.aberta.as_ref() {
                            a.lista.reset(a.linhas.len());
                            let alvo = a
                                .linhas
                                .iter()
                                .position(|l| matches!(l, Linha::NaoLidas(_)));
                            match alvo {
                                Some(i) => a.lista.scroll_to_reveal_item(i),
                                None => a.lista.scroll_to_end(),
                            }
                        }
                        zap.marcar_lida_se_focada(cx);
                    }
                    Err(e) => zap.avisar(format!("Não foi possível carregar a conversa: {e}"), cx),
                }
            },
        );
    }

    /// Página anterior quando a lista chega perto do topo.
    pub(crate) fn carregar_antigas(&mut self, cx: &mut Context<Self>) {
        let Some(a) = self.aberta.as_mut() else {
            return;
        };
        if a.carregando || !a.mais_antigas || a.mensagens.is_empty() {
            return;
        }
        a.carregando = true;
        let jid = a.jid.clone();
        let antes = a.mensagens[0].seq;
        let rota = format!(
            "/api/conversas/{}/mensagens?antes={antes}&limite=50",
            codificar(&jid)
        );
        self.chamar(
            cx,
            move |s| s.obter::<ListaMensagens>(&rota),
            move |zap, r, cx| {
                let Some(a) = zap.aberta.as_mut().filter(|a| a.jid == jid) else {
                    return;
                };
                a.carregando = false;
                match r {
                    Ok(l) => {
                        a.mais_antigas = l.mensagens.len() == 50;
                        let deslocar = a.primeira_nao_lida.is_some();
                        let n = mensagens::mesclar_antigas(&mut a.mensagens, l.mensagens);
                        if a.do_celular == DoCelular::Recebendo {
                            a.do_celular = if n == 0 {
                                DoCelular::NoInicio
                            } else {
                                DoCelular::Livre
                            };
                        }
                        if deslocar {
                            a.primeira_nao_lida = a.primeira_nao_lida.map(|i| i + n);
                        }
                        let antes = a.linhas.len();
                        let celular_no_topo = matches!(a.linhas.first(), Some(Linha::DoCelular));
                        zap.remontar(cx);
                        if let Some(a) = zap.aberta.as_ref() {
                            let (velhas, novas) =
                                troca_no_topo(antes, a.linhas.len(), celular_no_topo);
                            a.lista.splice(velhas, novas);
                        }
                    }
                    Err(e) => {
                        if a.do_celular == DoCelular::Recebendo {
                            a.do_celular = DoCelular::Livre;
                        }
                        zap.avisar(e.to_string(), cx)
                    }
                }
            },
        );
    }

    /// "Clique aqui para obter mensagens mais antigas do seu celular": pede a página anterior
    /// ao celular; ela chega pelo evento "antigas" e entra como uma página antiga comum.
    pub(crate) fn pedir_ao_celular(&mut self, cx: &mut Context<Self>) {
        let Some(a) = self
            .aberta
            .as_mut()
            .filter(|a| a.do_celular == DoCelular::Livre)
        else {
            return;
        };
        self.pedidos_celular += 1;
        let pedido = self.pedidos_celular;
        a.do_celular = DoCelular::Pedindo;
        a.pedido_celular = pedido;
        let jid = a.jid.clone();
        cx.notify();
        let rota = crate::acoes::rota_conversa(&jid, "anteriores");
        self.chamar(
            cx,
            move |s| s.enviar::<serde_json::Value>(&rota, &json!({})),
            move |zap, r, cx| {
                if let Err(e) = r {
                    if let Some(a) = zap.aberta.as_mut().filter(|a| a.jid == jid) {
                        a.do_celular = DoCelular::Livre;
                    }
                    zap.avisar(
                        format!("Não foi possível pedir as mensagens ao celular: {e}"),
                        cx,
                    );
                    return;
                }
                // Celular desligado ou sem internet não responde: o pedido volta a ficar
                // disponível depois do prazo.
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(PRAZO_DO_CELULAR).await;
                    this.update(cx, |zap, cx| {
                        if let Some(a) = zap
                            .aberta
                            .as_mut()
                            .filter(|a| a.pedido_celular == pedido && a.do_celular == DoCelular::Pedindo)
                        {
                            a.do_celular = DoCelular::Livre;
                            zap.avisar(
                                "O celular não respondeu. Confira se ele está conectado à internet.",
                                cx,
                            );
                        }
                    })
                    .ok();
                })
                .detach();
            },
        );
    }

    /// Resposta do celular a pedir_ao_celular: lê a página nova do histórico.
    fn receber_antigas(&mut self, jid: &str, cx: &mut Context<Self>) {
        let Some(a) = self.aberta.as_mut().filter(|a| a.jid == jid) else {
            return;
        };
        if a.do_celular != DoCelular::Pedindo {
            return;
        }
        a.do_celular = DoCelular::Recebendo;
        a.mais_antigas = true;
        a.carregando = false;
        self.carregar_antigas(cx);
    }

    fn carregar_detalhes(&self, jid: String, cx: &mut Context<Self>) {
        let grupo = jid.ends_with("@g.us");
        let rota = format!(
            "/api/conversas/{}/{}",
            codificar(&jid),
            if grupo { "grupo" } else { "contato" }
        );
        if grupo {
            self.chamar(
                cx,
                move |s| s.obter::<InfoGrupo>(&rota),
                move |zap, r, _| {
                    if let (Some(a), Ok(g)) = (zap.aberta.as_mut().filter(|a| a.jid == jid), r) {
                        a.grupo = Some(g);
                    }
                },
            );
        } else {
            self.chamar(
                cx,
                move |s| s.obter::<InfoContato>(&rota),
                move |zap, r, _| {
                    if let (Some(a), Ok(c)) = (zap.aberta.as_mut().filter(|a| a.jid == jid), r) {
                        a.contato = Some(c);
                    }
                },
            );
        }
    }

    pub(crate) fn recarregar_detalhes(&self, cx: &mut Context<Self>) {
        if let Some(a) = self.aberta.as_ref() {
            self.carregar_detalhes(a.jid.clone(), cx);
        }
    }

    pub(crate) fn fechar_conversa(&mut self, cx: &mut Context<Self>) {
        self.guardar_rascunho(cx);
        self.aberta = None;
        self.painel = None;
        self.selecao = None;
        self.resposta = None;
        self.emoji = false;
        self.anexos = false;
        self.informar_foco(cx);
        cx.notify();
    }

    pub(crate) fn guardar_rascunho(&mut self, cx: &mut Context<Self>) {
        if let Some(a) = self.aberta.as_ref() {
            let texto = self.compositor.read(cx).texto().to_owned();
            if texto.trim().is_empty() {
                self.rascunhos.remove(&a.jid);
            } else {
                self.rascunhos.insert(a.jid.clone(), texto);
            }
        }
    }

    pub(crate) fn informar_foco(&self, cx: &mut Context<Self>) {
        let conversa = self
            .aberta
            .as_ref()
            .map(|a| a.jid.clone())
            .unwrap_or_default();
        let focada = self.focada;
        self.chamar(
            cx,
            move |s| {
                s.enviar::<serde_json::Value>(
                    "/api/foco",
                    &json!({"conversa": conversa, "focada": focada}),
                )
            },
            |_, _, _| {},
        );
    }

    pub(crate) fn marcar_lida_se_focada(&mut self, cx: &mut Context<Self>) {
        if !self.focada || self.estado.anonimo {
            return;
        }
        let Some(jid) = self.aberta.as_ref().map(|a| a.jid.clone()) else {
            return;
        };
        if self
            .conversa(&jid)
            .is_some_and(|c| c.nao_lidas == 0 && !c.marcada_nao_lida)
        {
            return;
        }
        self.acao(
            format!("/api/conversas/{}/lida", codificar(&jid)),
            json!({}),
            cx,
        );
    }

    // ---------- Busca ----------

    fn ao_buscar(
        &mut self,
        _: &Entity<CampoTexto>,
        e: &EventoCampo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match e {
            EventoCampo::Mudou => {
                let termo = self.busca.read(cx).texto().to_owned();
                if self.lateral == Lateral::NovaConversa || self.lateral == Lateral::NovoGrupo {
                    self.carregar_contatos(termo, cx);
                } else if termo.trim().chars().count() >= 2 {
                    let t1 = termo.clone();
                    self.chamar(
                        cx,
                        move |s| {
                            s.obter::<ListaContatos>(&format!("/api/contatos?q={}", codificar(&t1)))
                        },
                        |zap, r, _| {
                            if let Ok(l) = r {
                                zap.busca_contatos = l.contatos;
                            }
                        },
                    );
                    self.chamar(
                        cx,
                        move |s| {
                            s.obter::<ListaBusca>(&format!("/api/busca?q={}", codificar(&termo)))
                        },
                        |zap, r, _| {
                            if let Ok(l) = r {
                                zap.busca_mensagens = l.mensagens;
                            }
                        },
                    );
                } else {
                    self.busca_contatos.clear();
                    self.busca_mensagens.clear();
                }
                cx.notify();
            }
            EventoCampo::Cancelar => {
                if self.fechar_sobreposicao() {
                    cx.notify();
                    return;
                }
                // Esc com texto limpa a pesquisa; com o campo vazio, volta uma camada.
                if self.busca.read(cx).texto().is_empty() {
                    self.fechar_camada(cx);
                    return;
                }
                self.busca.update(cx, |c, cx| c.limpar(cx));
                if self.aberta.is_some() {
                    crate::ui::campo::focar(&self.compositor, window, cx);
                }
            }
            EventoCampo::Confirmar => {
                if let Some(c) = self.visiveis(cx).first() {
                    let jid = c.jid.clone();
                    self.abrir(jid, cx);
                    crate::ui::campo::focar(&self.compositor, window, cx);
                }
            }
            _ => {}
        }
    }

    fn ao_buscar_na_conversa(
        &mut self,
        _: &Entity<CampoTexto>,
        e: &EventoCampo,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(e, EventoCampo::Cancelar) {
            self.fechar_camada(cx);
            return;
        }
        if !matches!(e, EventoCampo::Mudou) {
            return;
        }
        let Some(jid) = self.aberta.as_ref().map(|a| a.jid.clone()) else {
            return;
        };
        let termo = self.painel_busca.read(cx).texto().to_owned();
        if termo.trim().is_empty() {
            self.painel_achados.clear();
            cx.notify();
            return;
        }
        self.chamar(
            cx,
            move |s| {
                s.obter::<ListaBusca>(&format!(
                    "/api/busca?conversa={}&q={}",
                    codificar(&jid),
                    codificar(&termo)
                ))
            },
            |zap, r, _| {
                if let Ok(l) = r {
                    zap.painel_achados = l.mensagens;
                }
            },
        );
    }

    /// Abre a conversa e rola até a mensagem (carregando páginas antigas se preciso).
    pub(crate) fn ir_para_mensagem(
        &mut self,
        conversa: String,
        id: String,
        cx: &mut Context<Self>,
    ) {
        if self.aberta.as_ref().is_none_or(|a| a.jid != conversa) {
            self.abrir(conversa.clone(), cx);
        }
        self.procurar_mensagem(conversa, id, 0, cx);
    }

    fn procurar_mensagem(
        &mut self,
        conversa: String,
        id: String,
        tentativas: u32,
        cx: &mut Context<Self>,
    ) {
        let Some(a) = self.aberta.as_mut().filter(|a| a.jid == conversa) else {
            return;
        };
        if let Some(l) = a.linha_de(&id) {
            a.lista.scroll_to_reveal_item(l);
            a.destaque = Some(id.clone());
            cx.notify();
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(1600))
                    .await;
                this.update(cx, |zap, cx| {
                    if let Some(a) = zap.aberta.as_mut()
                        && a.destaque.as_deref() == Some(id.as_str())
                    {
                        a.destaque = None;
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
            return;
        }
        if tentativas > 40 || (a.carregada && !a.mais_antigas) {
            self.avisar("Mensagem não encontrada no histórico carregado", cx);
            return;
        }
        if a.carregada {
            self.carregar_antigas(cx);
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            this.update(cx, |zap, cx| {
                zap.procurar_mensagem(conversa, id, tentativas + 1, cx)
            })
            .ok();
        })
        .detach();
    }

    // ---------- Compositor ----------

    fn ao_compor(
        &mut self,
        _: &Entity<CampoTexto>,
        e: &EventoCampo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match e {
            EventoCampo::Mudou => {
                self.atualizar_mencoes(cx);
                self.avisar_digitando(cx);
                cx.notify();
            }
            EventoCampo::Confirmar => {
                if let Some(s) = self.sugestoes_mencao.atual().cloned() {
                    self.completar_mencao(&s.texto, cx);
                } else {
                    self.enviar_texto(window, cx);
                }
            }
            EventoCampo::Tab => {
                if let Some(s) = self.sugestoes_mencao.atual().cloned() {
                    self.completar_mencao(&s.texto, cx);
                }
            }
            EventoCampo::Cancelar => {
                if self.fechar_sobreposicao() {
                } else if !self.sugestoes_mencao.is_empty() {
                    self.fechar_sugestoes(cx);
                } else if self.resposta.is_some() {
                    self.resposta = None;
                } else if self.emoji || self.anexos {
                    self.emoji = false;
                    self.anexos = false;
                } else {
                    self.fechar_conversa(cx);
                }
                cx.notify();
            }
            EventoCampo::CimaNoInicio => {
                if !self.sugestoes_mencao.is_empty() {
                    self.sugestoes_mencao.subir();
                    cx.notify();
                } else if self.compositor.read(cx).texto().is_empty() {
                    self.editar_ultima(window, cx);
                }
            }
            EventoCampo::BaixoNoFim if !self.sugestoes_mencao.is_empty() => {
                self.sugestoes_mencao.descer();
                cx.notify();
            }
            EventoCampo::ColarImagem(img) => {
                let (mime, ext) = match img.format {
                    ImageFormat::Png => ("image/png", "png"),
                    ImageFormat::Jpeg => ("image/jpeg", "jpg"),
                    ImageFormat::Webp => ("image/webp", "webp"),
                    ImageFormat::Gif => ("image/gif", "gif"),
                    _ => ("image/png", "png"),
                };
                let arquivo = Arquivo {
                    nome: format!("imagem-colada.{ext}"),
                    mime: mime.into(),
                    dados: Arc::new(img.bytes.clone()),
                    imagem: Some(Arc::new(img.clone())),
                };
                self.preparar_envio(vec![arquivo], window, cx);
            }
            _ => {}
        }
    }

    fn avisar_digitando(&mut self, cx: &mut Context<Self>) {
        let Some(jid) = self.aberta.as_ref().map(|a| a.jid.clone()) else {
            return;
        };
        if self.estado.anonimo || self.compositor.read(cx).texto().is_empty() {
            return;
        }
        if self
            .ultimo_digitando
            .is_some_and(|t| t.elapsed() < Duration::from_secs(4))
        {
            self.ultimo_digitando = Some(Instant::now());
            return;
        }
        self.ultimo_digitando = Some(Instant::now());
        let rota = format!("/api/conversas/{}/digitando", codificar(&jid));
        self.chamar(
            cx,
            {
                let rota = rota.clone();
                move |s| s.enviar::<serde_json::Value>(&rota, &json!({"sim": true}))
            },
            |_, _, _| {},
        );
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                let parar = this
                    .update(cx, |zap, _| {
                        zap.ultimo_digitando
                            .is_none_or(|t| t.elapsed() >= Duration::from_secs(5))
                    })
                    .unwrap_or(true);
                if parar {
                    break;
                }
            }
            this.update(cx, |zap, cx| {
                zap.ultimo_digitando = None;
                zap.chamar(
                    cx,
                    move |s| s.enviar::<serde_json::Value>(&rota, &json!({"sim": false})),
                    |_, _, _| {},
                );
            })
            .ok();
        })
        .detach();
    }

    /// Sugestões de menção quando o texto antes do cursor termina em `@termo` (grupos); com elas
    /// abertas, as setas do campo escolhem a sugestão.
    fn atualizar_mencoes(&mut self, cx: &mut Context<Self>) {
        let campo = self.compositor.read(cx);
        let antes = &campo.texto()[..campo.edicao.cursor()];
        self.sugestoes_mencao = self
            .aberta
            .as_ref()
            .and_then(|a| a.grupo.as_ref())
            .map(|g| crate::modelo::mencao::Sugestoes::para(antes, &g.participantes))
            .unwrap_or_default();
        self.ligar_setas_das_sugestoes(cx);
    }

    fn ligar_setas_das_sugestoes(&mut self, cx: &mut Context<Self>) {
        let abertas = !self.sugestoes_mencao.is_empty();
        self.compositor
            .update(cx, |c, _| c.setas_para_fora = abertas);
    }

    /// Troca o `@termo` antes do cursor por `@Nome `; o envio troca o nome pelo JID.
    pub(crate) fn completar_mencao(&mut self, nome: &str, cx: &mut Context<Self>) {
        self.compositor.update(cx, |c, cx| {
            let cursor = c.edicao.cursor();
            if let Some(at) = c.texto()[..cursor].rfind('@') {
                c.substituir(
                    at..cursor,
                    &crate::modelo::mencao::texto_completado(nome),
                    cx,
                );
            }
        });
        self.fechar_sugestoes(cx);
        cx.notify();
    }

    pub(crate) fn fechar_sugestoes(&mut self, cx: &mut Context<Self>) {
        self.sugestoes_mencao = crate::modelo::mencao::Sugestoes::default();
        self.ligar_setas_das_sugestoes(cx);
    }

    pub(crate) fn enviar_texto(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let texto = self.compositor.read(cx).texto().trim_end().to_owned();
        if texto.trim().is_empty() {
            return;
        }
        let Some(jid) = self.aberta.as_ref().map(|a| a.jid.clone()) else {
            return;
        };
        let cita = self.resposta.take().map(|m| m.id).unwrap_or_default();
        let (texto, mencoes) = match self.aberta.as_ref().and_then(|a| a.grupo.as_ref()) {
            Some(g) => crate::modelo::mencao::para_envio(&texto, &g.participantes),
            None => (texto, Vec::new()),
        };
        self.compositor.update(cx, |c, cx| c.limpar(cx));
        self.rascunhos.remove(&jid);
        self.ultimo_digitando = None;
        crate::ui::campo::focar(&self.compositor, window, cx);
        if let Some(a) = self.aberta.as_ref() {
            a.lista.scroll_to_end();
            a.lista.set_follow_mode(gpui::FollowMode::Tail);
        }
        let rota = format!("/api/conversas/{}/mensagens", codificar(&jid));
        self.chamar(
            cx,
            move |s| {
                s.enviar::<Mensagem>(
                    &rota,
                    &json!({"texto": texto, "citaId": cita, "mencoes": mencoes}),
                )
            },
            |zap, r, cx| match r {
                Ok(m) => zap.receber_mensagem(m, cx),
                Err(e) => zap.avisar(e.aviso_de_envio("Mensagem não enviada"), cx),
            },
        );
    }

    pub(crate) fn editar_ultima(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let agora = Timestamp::now().as_second();
        let ultima = self.aberta.as_ref().and_then(|a| {
            a.mensagens
                .iter()
                .rev()
                .find(|m| m.de_mim && m.tipo == "texto" && !m.apagada && agora - m.em < 15 * 60)
                .cloned()
        });
        if let Some(m) = ultima {
            self.abrir_edicao(m, window, cx);
        }
    }

    pub(crate) fn abrir_edicao(
        &mut self,
        m: Mensagem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let campo = cx.new(|cx| {
            let mut c = CampoTexto::new("Editar mensagem", true, cx);
            c.edicao.definir(&m.texto);
            c
        });
        let sub = cx.subscribe_in(&campo, window, |zap, campo, e, window, cx| match e {
            EventoCampo::Confirmar => {
                let texto = campo.read(cx).texto().to_owned();
                zap.salvar_edicao(texto, window, cx);
            }
            EventoCampo::Cancelar => {
                zap.dialogo = None;
                cx.notify();
            }
            _ => {}
        });
        self.assinaturas.push(sub);
        crate::ui::campo::focar(&campo, window, cx);
        self.dialogo = Some(Dialogo::Editar {
            msg: Box::new(m),
            campo,
        });
        self.menu = None;
        cx.notify();
    }

    pub(crate) fn salvar_edicao(
        &mut self,
        texto: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Dialogo::Editar { msg, .. }) = self.dialogo.take() else {
            return;
        };
        if texto.trim().is_empty() || texto == msg.texto {
            cx.notify();
            return;
        }
        let rota = format!(
            "/api/conversas/{}/mensagens/{}/editar",
            codificar(&msg.conversa),
            codificar(&msg.id)
        );
        self.acao(rota, json!({"texto": texto}), cx);
        crate::ui::campo::focar(&self.compositor, window, cx);
        cx.notify();
    }

    // ---------- Envio de arquivos ----------

    pub(crate) fn preparar_envio(
        &mut self,
        arquivos: Vec<Arquivo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if arquivos.is_empty() || self.aberta.is_none() {
            return;
        }
        let legenda = cx.new(|cx| CampoTexto::new("Adicione uma legenda", true, cx));
        let sub = cx.subscribe_in(&legenda, window, |zap, _, e, window, cx| match e {
            EventoCampo::Confirmar => zap.enviar_arquivos(window, cx),
            EventoCampo::Cancelar => {
                zap.dialogo = None;
                cx.notify();
            }
            _ => {}
        });
        self.assinaturas.push(sub);
        crate::ui::campo::focar(&legenda, window, cx);
        self.anexos = false;
        self.dialogo = Some(Dialogo::EnviarArquivos {
            arquivos,
            legenda,
            atual: 0,
        });
        cx.notify();
    }

    pub(crate) fn enviar_arquivos(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialogo::EnviarArquivos {
            arquivos, legenda, ..
        }) = self.dialogo.take()
        else {
            return;
        };
        let Some(jid) = self.aberta.as_ref().map(|a| a.jid.clone()) else {
            return;
        };
        let texto = legenda.read(cx).texto().trim().to_owned();
        let cita = self.resposta.take().map(|m| m.id).unwrap_or_default();
        for (i, a) in arquivos.into_iter().enumerate() {
            let tipo = tipo_de_envio(&a.mime);
            // Só o primeiro leva a legenda e a resposta, como no WhatsApp.
            let legenda = if i == 0 { texto.clone() } else { String::new() };
            let cita = if i == 0 { cita.clone() } else { String::new() };
            self.enviar_midia(jid.clone(), a, tipo, legenda, cita, cx);
        }
        crate::ui::campo::focar(&self.compositor, window, cx);
        cx.notify();
    }

    pub(crate) fn enviar_midia(
        &mut self,
        jid: String,
        a: Arquivo,
        tipo: &'static str,
        legenda: String,
        cita: String,
        cx: &mut Context<Self>,
    ) {
        self.avisar(format!("Enviando {}…", a.nome), cx);
        self.chamar(
            cx,
            move |s| {
                s.enviar_midia(&EnvioMidia {
                    conversa: &jid,
                    tipo,
                    mime: &a.mime,
                    nome: &a.nome,
                    legenda: &legenda,
                    cita_id: &cita,
                    dados: &a.dados,
                })
            },
            |zap, r, cx| match r {
                Ok(m) => {
                    zap.aviso = None;
                    zap.receber_mensagem(m, cx);
                }
                Err(e) => zap.avisar(e.aviso_de_envio("Arquivo não enviado"), cx),
            },
        );
    }

    // ---------- Imagens ----------

    /// Imagem por chave (`foto:<jid>`, `mini:<conv>/<id>`, `midia:<conv>/<id>`), buscada uma vez.
    pub(crate) fn imagem(
        &mut self,
        chave: &str,
        rota: String,
        cx: &mut Context<Self>,
    ) -> Option<Arc<Image>> {
        if let Some(i) = self.imagens.get(chave) {
            return i.clone();
        }
        self.imagens.insert(chave.to_owned(), None);
        let chave = chave.to_owned();
        let sessao = self.sessao.clone();
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_spawn(async move { sessao.bytes(&rota) })
                .await;
            if let Ok(bytes) = r
                && let Some(formato) = formato_imagem(&bytes)
            {
                this.update(cx, |zap, cx| {
                    zap.imagens
                        .insert(chave, Some(Arc::new(Image::from_bytes(formato, bytes))));
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
        None
    }

    /// Foto de perfil. Sem id (nunca buscada, ou pessoa sem conversa) também pede: o serviço busca no
    /// WhatsApp e avisa com [`Evento::Conversa`], que refaz o pedido; "sem foto" fica guardado lá.
    pub(crate) fn foto(
        &mut self,
        jid: &str,
        foto_id: &str,
        cx: &mut Context<Self>,
    ) -> Option<Arc<Image>> {
        if jid.is_empty() {
            return None;
        }
        self.imagem(
            &format!("foto:{foto_id}:{jid}"),
            format!(
                "/api/conversas/{}/foto?v={}",
                codificar(jid),
                codificar(foto_id)
            ),
            cx,
        )
    }

    pub(crate) fn miniatura(&mut self, m: &Mensagem, cx: &mut Context<Self>) -> Option<Arc<Image>> {
        self.imagem(
            &format!("mini:{}/{}", m.conversa, m.id),
            format!(
                "/api/conversas/{}/mensagens/{}/miniatura",
                codificar(&m.conversa),
                codificar(&m.id)
            ),
            cx,
        )
    }

    /// O quadro nítido do vídeo, que o serviço tira do começo do arquivo.
    pub(crate) fn previa_do_video(
        &mut self,
        m: &Mensagem,
        cx: &mut Context<Self>,
    ) -> Option<Arc<Image>> {
        self.imagem(
            &format!("previa:{}", chave_midia(m)),
            format!(
                "/api/conversas/{}/mensagens/{}/previa",
                codificar(&m.conversa),
                codificar(&m.id)
            ),
            cx,
        )
    }

    /// Foto da mensagem, baixada uma vez; a falha fica em `baixas` para o balão mostrar.
    pub(crate) fn midia_imagem(
        &mut self,
        m: &Mensagem,
        cx: &mut Context<Self>,
    ) -> Option<Arc<Image>> {
        let chave = format!("midia:{}", chave_midia(m));
        if let Some(i) = self.imagens.get(&chave) {
            return i.clone();
        }
        self.imagens.insert(chave, None);
        self.baixar_midia(m.clone(), Destino::Balao, cx);
        None
    }

    /// Baixa a mídia de uma mensagem com o estado no balão (anel, pílula, tique).
    pub(crate) fn baixar_midia(&mut self, m: Mensagem, destino: Destino, cx: &mut Context<Self>) {
        let chave = chave_midia(&m);
        let atual = self.baixas.get(&chave).cloned();
        if atual.as_ref().is_some_and(Baixa::girando) || atual == Some(Baixa::Perdida) {
            return;
        }
        let reenviar = atual.as_ref().is_some_and(Baixa::pede_ao_celular);
        let em_curso = if reenviar {
            Baixa::Pedindo
        } else {
            Baixa::Baixando
        };
        self.baixas.insert(chave.clone(), em_curso.clone());
        cx.notify();
        let (conversa, id) = (m.conversa.clone(), m.id.clone());
        let tarefa = self.chamar_cancelavel(
            cx,
            move |s| crate::rotas::midia(s, &conversa, &id, reenviar),
            move |zap, r, cx| match r {
                Ok(bytes) => zap.midia_chegou(&m, bytes, destino, cx),
                Err(e) => {
                    let proximo = em_curso.apos_erro(e.codigo(), &e.to_string());
                    // A foto do balão pede sozinha ao aparecer: com a rede caída, um aviso por
                    // foto viraria uma enxurrada. O aviso fica para o clique de salvar ou abrir;
                    // o leitor de PDF mostra o motivo no lugar das páginas.
                    if let (Baixa::Falhou(motivo), false) =
                        (&proximo, matches!(destino, Destino::Balao | Destino::Ler))
                    {
                        zap.avisar(format!("Não foi possível baixar: {motivo}"), cx);
                    }
                    let chave = chave_midia(&m);
                    zap.video_nao_chegou(&chave);
                    let perdida = em_curso == Baixa::Pedindo && proximo == Baixa::Perdida;
                    zap.baixas.insert(chave, proximo);
                    // Quem clicou para baixar fica sabendo que o celular também não tem.
                    if perdida {
                        zap.avisar_perdida(&m, cx);
                    }
                }
            },
        );
        self.baixando.insert(chave, tarefa);
    }

    /// O X do anel: o botão de baixar volta, e o que ainda chegar é descartado.
    pub(crate) fn cancelar_baixa(&mut self, m: &Mensagem, cx: &mut Context<Self>) {
        self.cancelar_baixa_de(&chave_midia(m), cx);
    }

    /// O mesmo, pela [`chave_midia`].
    pub(crate) fn cancelar_baixa_de(&mut self, chave: &str, cx: &mut Context<Self>) {
        let Some(parada) = self.baixas.get(chave).and_then(Baixa::cancelada) else {
            return;
        };
        self.baixando.remove(chave);
        self.video_nao_chegou(chave);
        self.baixas.insert(chave.to_owned(), parada);
        cx.notify();
    }

    /// Diz que o celular também não tem mais a mídia.
    pub(crate) fn avisar_perdida(&mut self, m: &Mensagem, cx: &mut Context<Self>) {
        let gif = m.midia.as_ref().is_some_and(|d| d.gif);
        let (titulo, texto) = crate::modelo::baixa::aviso_de_perdida(&m.tipo, gif);
        self.menu = None;
        self.dialogo = Some(Dialogo::Aviso { titulo, texto });
        cx.notify();
    }

    fn midia_chegou(
        &mut self,
        m: &Mensagem,
        bytes: Vec<u8>,
        destino: Destino,
        cx: &mut Context<Self>,
    ) {
        let chave = chave_midia(m);
        self.baixas.remove(&chave);
        // Sem prévia enquanto o vídeo estava vencido, agora ela sai do arquivo.
        let previa = format!("previa:{chave}");
        if self.imagens.get(&previa).is_some_and(Option::is_none) {
            self.imagens.remove(&previa);
        }
        if destino == Destino::Ler {
            self.pdf_chegou(&chave, bytes, cx);
            return;
        }
        // O leitor aberto durante outro download do mesmo arquivo aproveita o que chegou.
        if self.pdf_espera(&chave) {
            self.pdf_chegou(&chave, bytes.clone(), cx);
        }
        if destino == Destino::Balao {
            if let Some(formato) = formato_imagem(&bytes) {
                self.imagens.insert(
                    format!("midia:{chave}"),
                    Some(Arc::new(Image::from_bytes(formato, bytes))),
                );
            }
            return;
        }
        if destino == Destino::Tocar {
            self.video_chegou(&chave, bytes, cx);
            return;
        }
        let nome = nome_arquivo(m);
        match crate::midia::salvar(&nome, &bytes, destino == Destino::Salvar) {
            Ok(caminho) if destino == Destino::Salvar => {
                if m.tipo == "documento" {
                    self.baixas.insert(chave, Baixa::Salvo);
                }
                self.avisar(format!("Salvo em {}", caminho.display()), cx);
            }
            Ok(caminho) => cx.open_with_system(&caminho),
            Err(e) => self.avisar(format!("Não foi possível salvar: {e}"), cx),
        }
    }

    /// Baixa a mídia para a pasta de downloads e abre com o programa do sistema.
    pub(crate) fn abrir_midia(&mut self, m: Mensagem, salvar: bool, cx: &mut Context<Self>) {
        let destino = if salvar {
            Destino::Salvar
        } else {
            Destino::Abrir
        };
        self.baixar_midia(m, destino, cx);
    }

    // ---------- Grupo ----------

    pub(crate) fn criar_grupo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let nome = self.nome_grupo.read(cx).texto().trim().to_owned();
        if nome.is_empty() {
            self.avisar("Dê um nome ao grupo", cx);
            return;
        }
        let membros: Vec<String> = self.novo_grupo.iter().map(|c| c.jid.clone()).collect();
        self.chamar(
            cx,
            move |s| {
                s.enviar::<zap_api::GrupoCriado>(
                    "/api/grupos",
                    &json!({"nome": nome, "membros": membros}),
                )
            },
            |zap, r, cx| match r {
                Ok(g) => {
                    for f in &g.falhas {
                        zap.avisar(format!("{}: {}", f.nome, f.motivo), cx);
                    }
                    zap.novo_grupo.clear();
                    zap.nome_grupo.update(cx, |c, cx| c.limpar(cx));
                    zap.lateral = Lateral::Conversas;
                    zap.carregar_conversas(cx);
                    zap.abrir(g.jid, cx);
                }
                Err(e) => zap.avisar(e.to_string(), cx),
            },
        );
        let _ = window;
    }
}

pub(crate) fn aparencia_de(a: WindowAppearance) -> Aparencia {
    match a {
        WindowAppearance::Dark | WindowAppearance::VibrantDark => Aparencia::Escuro,
        _ => Aparencia::Claro,
    }
}

/// Para onde vai a mídia baixada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Destino {
    /// A foto do próprio balão.
    Balao,
    /// O vídeo ou o GIF aberto na janela.
    Tocar,
    /// O PDF aberto no visualizador.
    Ler,
    /// Downloads, com o aviso "Salvo em".
    Salvar,
    /// Downloads, aberta com o programa do sistema.
    Abrir,
}

/// Chave da mensagem nos estados por mensagem (`conversa/id`).
pub(crate) fn chave_midia(m: &Mensagem) -> String {
    chave_mensagem(&m.conversa, &m.id)
}

/// Chave de uma mensagem pela conversa e pelo id.
pub(crate) fn chave_mensagem(conversa: &str, id: &str) -> String {
    format!("{conversa}/{id}")
}

pub(crate) fn rota_midia(m: &Mensagem) -> String {
    crate::acoes::rota_da_mensagem(&m.conversa, &m.id, "midia")
}

pub(crate) fn nome_arquivo(m: &Mensagem) -> String {
    let midia = m.midia.clone().unwrap_or_default();
    if !midia.nome_arquivo.is_empty() {
        return midia.nome_arquivo;
    }
    let ext = midia
        .mime
        .split(';')
        .next()
        .and_then(|t| t.split('/').nth(1))
        .map(|e| match e {
            "jpeg" => "jpg",
            "quicktime" => "mov",
            "ogg" => "ogg",
            e => e,
        })
        .unwrap_or("bin");
    format!("WhatsApp {}-{}.{ext}", m.tipo, &m.id[..m.id.len().min(8)])
}

/// Tipo do envio pela API (o campo `tipo`) a partir do mime.
pub(crate) fn tipo_de_envio(mime: &str) -> &'static str {
    let base = mime.split(';').next().unwrap_or_default();
    if base.starts_with("image/") && base != "image/svg+xml" {
        "imagem"
    } else if base.starts_with("video/") {
        "video"
    } else if base.starts_with("audio/") {
        "audio"
    } else {
        "documento"
    }
}

pub(crate) fn formato_imagem(b: &[u8]) -> Option<ImageFormat> {
    match b {
        [0xff, 0xd8, ..] => Some(ImageFormat::Jpeg),
        [0x89, b'P', b'N', b'G', ..] => Some(ImageFormat::Png),
        [b'G', b'I', b'F', ..] => Some(ImageFormat::Gif),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some(ImageFormat::Webp),
        [b'B', b'M', ..] => Some(ImageFormat::Bmp),
        _ => None,
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn linhas_que_entram_no_topo() {
        // Página antiga com 3 linhas novas acima da antiga primeira (que pode ter mudado).
        assert_eq!(troca_no_topo(10, 13, false), (0..1, 4));
        // Com a linha do celular no topo, a primeira linha real (o dia) também é refeita.
        assert_eq!(troca_no_topo(10, 13, true), (0..2, 5));
        // O celular respondeu vazio: some a linha do pedido e o dia é refeito.
        assert_eq!(troca_no_topo(10, 9, true), (0..2, 1));
        assert_eq!(troca_no_topo(0, 5, false), (0..0, 5));
    }

    #[test]
    fn pede_ao_celular_so_no_topo_do_historico_local() {
        use DoCelular::*;
        let g = "1@g.us";
        assert!(mostrar_pedido_ao_celular(g, true, true, false, Livre));
        assert!(mostrar_pedido_ao_celular(g, true, true, false, Pedindo));
        // Ainda há páginas neste computador, ou a conversa ainda não carregou.
        assert!(!mostrar_pedido_ao_celular(g, true, true, true, Livre));
        assert!(!mostrar_pedido_ao_celular(g, true, false, false, Livre));
        // O celular já respondeu que não tem mais nada.
        assert!(!mostrar_pedido_ao_celular(g, true, true, false, NoInicio));
        // Sem mensagem de referência não há o que pedir, e canal não tem histórico no celular.
        assert!(!mostrar_pedido_ao_celular(g, false, true, false, Livre));
        assert!(!mostrar_pedido_ao_celular(
            "1@newsletter",
            true,
            true,
            false,
            Livre
        ));
    }

    #[test]
    fn esc_volta_para_a_tela_mae() {
        assert_eq!(
            Lateral::Configuracoes(SubConfig::Armazenamento).mae(),
            Lateral::Configuracoes(SubConfig::Raiz)
        );
        assert_eq!(
            Lateral::Configuracoes(SubConfig::Raiz).mae(),
            Lateral::Conversas
        );
        assert_eq!(Lateral::NovoGrupoNome.mae(), Lateral::NovoGrupo);
        assert_eq!(Lateral::NovoGrupo.mae(), Lateral::NovaConversa);
        assert_eq!(Lateral::Arquivadas.mae(), Lateral::Conversas);
    }

    #[test]
    fn tipo_de_envio_pelo_mime() {
        assert_eq!(tipo_de_envio("image/png"), "imagem");
        assert_eq!(tipo_de_envio("video/mp4"), "video");
        assert_eq!(tipo_de_envio("audio/ogg; codecs=opus"), "audio");
        assert_eq!(tipo_de_envio("application/pdf"), "documento");
        assert_eq!(tipo_de_envio("text/plain"), "documento");
    }

    #[test]
    fn formato_pela_assinatura() {
        assert_eq!(formato_imagem(&[0xff, 0xd8, 0xff]), Some(ImageFormat::Jpeg));
        assert_eq!(formato_imagem(b"\x89PNG\r\n"), Some(ImageFormat::Png));
        assert_eq!(formato_imagem(b"RIFF1234WEBPVP8"), Some(ImageFormat::Webp));
        assert_eq!(formato_imagem(b"%PDF"), None);
    }
}
