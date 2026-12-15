//! Ações da interface e envios: conversa, mensagens, mídia, contatos, grupos, conta, modo
//! anônimo, mensagens anteriores, menus interativos, envios dos agentes e foto de perfil.
//!
//! [`Acoes`] é o que o servidor da 5.4 chama em cada rota: cada método valida o pedido, espera a
//! conexão (até [`ESPERA_RECONEXAO`]), chama o motor, grava o resultado no histórico e publica o
//! que mudou. A falha é um [`ErroAcao`], que o servidor traduz no status HTTP.

mod agentes;
mod anonimo;
mod anteriores;
mod conta;
mod contatos;
mod conversa;
mod envio;
mod erro;
mod grupos;
mod interacao;
mod mensagens;
mod midia;
mod perfil;
mod preparo;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use wacore_binary::Jid;
use waproto::whatsapp as wa;

use zap_api::{Evento, MensagemUI};
use zap_historico::Mensagem;
use zap_motor_contrato::{Motor, PedidoEnvio, ResultadoEnvio};

use crate::gravador::{Gravador, precisa_bruto, serializar};
use crate::midia::Midias;
use crate::servico::Servico;
use crate::tarefa::aguardar;

pub(crate) use agentes::tipo_midia;
pub(crate) use interacao::MAXIMO_OPCAO;

pub use envio::MENCAO_TODOS;
pub use erro::ErroAcao;
pub use interacao::ExtensaoAcoes;
pub use midia::EnvioMidia;
pub use perfil::{FotoAgentes, PerfilAgentes};
pub use preparo::{Ffmpeg, Preparada, PreparadorMidia, Voz};

use erro::invalido;

/// Quanto uma ação (e a troca da foto da conta, em `fotos`) espera a conexão voltar (boot, queda
/// de rede) antes de desistir.
pub const ESPERA_RECONEXAO: Duration = Duration::from_secs(60);

/// Prazo de um envio sem arquivo, o mesmo do socket (`zap_sock::PRAZO_ENVIO`): vencido, a
/// mensagem pode ter saído ([`ErroAcao::Prazo`]).
pub(super) const PRAZO_ENVIO: Duration = zap_sock::PRAZO_ENVIO;

/// As ações e os envios de uma conta. Clonar é barato e compartilha o mesmo estado.
#[derive(Clone)]
pub struct Acoes {
    servico: Servico,
    gravador: Gravador,
    estado: Arc<Estado>,
    /// O cache onde fica a mídia enviada; sem ele, a mídia é baixada de volta quando abrirem.
    midias: Option<Midias>,
    preparador: Arc<dyn PreparadorMidia>,
}

/// O estado em memória das ações.
#[derive(Default)]
struct Estado {
    /// Modo anônimo, lido do histórico ao subir ([`Acoes::carregar_modo_anonimo`]).
    anonimo: AtomicBool,
    /// Presença pedida pela janela, antes do filtro do modo anônimo; a trava ordena os envios.
    quer_online: tokio::sync::Mutex<bool>,
}

impl Acoes {
    /// Monta as ações sobre o serviço e o gravador da conta (a lista de bloqueio em memória fica
    /// no gravador).
    pub fn novo(servico: Servico, gravador: Gravador) -> Self {
        Self {
            servico,
            gravador,
            estado: Arc::default(),
            midias: None,
            preparador: Arc::new(Ffmpeg),
        }
    }

    /// Guarda a mídia enviada no cache de mídia da conta.
    #[must_use]
    pub fn com_midias(mut self, midias: Midias) -> Self {
        self.midias = Some(midias);
        self
    }

    /// Troca o preparo de vídeo e voz ([`Ffmpeg`] por padrão).
    #[must_use]
    pub fn com_preparador(mut self, preparador: Arc<dyn PreparadorMidia>) -> Self {
        self.preparador = preparador;
        self
    }

    fn motor(&self) -> &dyn Motor {
        self.servico.motor()
    }

    /// Espera a conexão voltar, até [`ESPERA_RECONEXAO`], antes de desistir.
    pub(crate) async fn garantir_conexao(&self) -> Result<(), ErroAcao> {
        if self.motor().conectado() || self.motor().esperar_conexao(ESPERA_RECONEXAO).await {
            Ok(())
        } else {
            Err(ErroAcao::SemConexao(ESPERA_RECONEXAO))
        }
    }

    /// Se o que chegou com a conta fora já foi gravado, sem voto perdido
    /// ([`Gravador::sincronizado`]).
    pub(crate) async fn sincronizada(&self) -> bool {
        self.gravador.sincronizado().await.is_ok()
    }

    /// O telefone da conta, sem aparelho; vazio antes do pareamento.
    fn eu(&self) -> String {
        self.motor()
            .eu()
            .map(|j| j.to_non_ad().to_string())
            .unwrap_or_default()
    }

    /// O instante do relógio do serviço, em segundos Unix.
    fn agora(&self) -> i64 {
        self.servico.relogio().agora().as_second()
    }

    /// Envia uma mensagem nova com o temporizador da conversa, como o celular faz: sem ele, ela
    /// não some para quem recebe numa conversa com mensagens temporárias. O motor põe a
    /// expiração no contexto da mensagem.
    async fn enviar_nova(
        &self,
        para: Jid,
        mensagem: wa::Message,
        prazo: Duration,
    ) -> Result<ResultadoEnvio, ErroAcao> {
        let conversa = para.to_non_ad().to_string();
        let lido = self
            .servico
            .banco()
            .ler(move |h| h.temporarias_de(&conversa))
            .await;
        let mut pedido = PedidoEnvio::new(para, mensagem);
        match lido {
            Ok(0) => {}
            Ok(segundos) => pedido = pedido.com_expiracao(segundos),
            Err(erro) => log::warn!(
                "não foi possível ler o temporizador da conversa {}: {erro}",
                pedido.para
            ),
        }
        self.enviar_ao_motor(pedido, prazo).await
    }

    /// Entrega o pedido ao motor dentro do prazo.
    async fn enviar_ao_motor(
        &self,
        pedido: PedidoEnvio,
        prazo: Duration,
    ) -> Result<ResultadoEnvio, ErroAcao> {
        let destino = pedido.para.clone();
        match tokio::time::timeout(prazo, self.motor().enviar(pedido)).await {
            Ok(Ok(resultado)) => {
                log::info!("envio ok: destino={destino} id={}", resultado.id);
                Ok(resultado)
            }
            Ok(Err(erro)) => {
                log::warn!("envio falhou: destino={destino} erro={erro}");
                Err(ErroAcao::from(erro))
            }
            Err(_) => {
                log::warn!("envio sem resposta em {prazo:?}: destino={destino}");
                Err(ErroAcao::Prazo(prazo))
            }
        }
    }

    /// Espera a chamada ao motor dentro do prazo de envio: vencido, a mensagem pode ter saído.
    async fn prazo<T>(
        &self,
        chamada: impl Future<Output = Result<T, zap_motor_contrato::ErroMotor>>,
    ) -> Result<T, ErroAcao> {
        match tokio::time::timeout(PRAZO_ENVIO, chamada).await {
            Ok(resultado) => Ok(resultado?),
            Err(_) => Err(ErroAcao::Prazo(PRAZO_ENVIO)),
        }
    }

    /// Grava a mensagem que acabou de sair e a publica, numa tarefa própria: a mensagem já saiu,
    /// então a gravação termina mesmo que quem pediu desista (janela fechada logo depois do
    /// Enter), senão ela some do histórico. `enviada` é o conteúdo que o motor enviou.
    async fn registrar_enviada(&self, mut gravar: Mensagem, enviada: &wa::Message) -> MensagemUI {
        if precisa_bruto(enviada) {
            gravar.bruto = serializar(enviada);
        }
        let basica = MensagemUI {
            conversa: gravar.conversa.clone(),
            id: gravar.id.clone(),
            remetente: gravar.remetente.clone(),
            autor: "Você".to_owned(),
            de_mim: true,
            em: gravar.em,
            tipo: gravar.tipo.clone(),
            texto: gravar.texto.clone(),
            estado: gravar.estado.clone(),
            ..MensagemUI::default()
        };
        let acoes = self.clone();
        let tarefa = tokio::spawn(async move { acoes.gravar_e_publicar(gravar, basica).await });
        aguardar(tarefa).await
    }

    async fn gravar_e_publicar(&self, gravar: Mensagem, basica: MensagemUI) -> MensagemUI {
        let (conversa, id) = (gravar.conversa.clone(), gravar.id.clone());
        if let Err(erro) = self
            .servico
            .banco()
            .usar(move |h| h.salvar_mensagem(&gravar))
            .await
        {
            log::error!("envio ok, mas falhou ao gravar no histórico: {erro}");
        }
        // Enviada de qualquer forma: sem a leitura, devolve o básico para a página.
        let mensagem = self.mensagem_ui(&conversa, &id).await.unwrap_or(basica);
        self.servico
            .publicar(Evento::Mensagem(Box::new(mensagem.clone())));
        self.servico.publicar_conversa(&conversa);
        mensagem
    }

    /// A mensagem como a página a vê, ou `None` quando não está no histórico.
    async fn mensagem_ui(&self, conversa: &str, id: &str) -> Option<MensagemUI> {
        let (c, i) = (conversa.to_owned(), id.to_owned());
        self.servico
            .banco()
            .ler(move |h| h.mensagem_por_id(&c, &i))
            .await
            .ok()
    }
}

/// Lê o JID: texto sem servidor ou com servidor desconhecido é inválido.
pub(crate) fn parse_jid(texto: &str) -> Result<Jid, ErroAcao> {
    texto
        .parse::<Jid>()
        .map_err(|_| invalido(format!("JID inválido {texto:?}")))
}
