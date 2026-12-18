//! O processo do tray: liga o [`Nucleo`] ao histórico, ao socket, ao D-Bus e à janela.
//!
//! Threads:
//! - a que chama [`rodar`] roda o laço do núcleo, com o histórico aberto em modo leitura a cada
//!   contagem (no máximo uma a cada 500 ms) e a cada notificação;
//! - `zap-tray-dbus`, no Linux: runtime tokio de uma thread com o ícone (`ksni`) e as
//!   notificações (`zbus`);
//! - `zap-tray-win32`, no Windows: a fila de mensagens com o ícone (`tray-icon`) e os toasts
//!   (`crate::bandeja_win`);
//! - `zap-tray-eventos`: a escuta do SSE de `/eventos`, com reconexão a cada 5 s (`zap-sock`);
//! - `zap-tray-socket`: os pedidos ao socket, um por vez, para uma chamada lenta não travar o
//!   menu.

use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use jiff::Timestamp;
use jiff::tz::TimeZone;
#[cfg(unix)]
use ksni::TrayMethods;
#[cfg(unix)]
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use zap_api::{CorpoChamada, RespostaOk, ResumoConversa};
use zap_historico::{Chave, ErroHistorico, Historico};
use zap_sock::{Cliente, ErroSock, Notificacao, Parada};

#[cfg(unix)]
use crate::avisos::Notificador;
use crate::avisos::{Aviso, ComandoAviso};
#[cfg(unix)]
use crate::bandeja::Bandeja;
#[cfg(windows)]
use crate::bandeja_win::atender as atender_bandeja;
use crate::janela::{DesktopReal, Janela, escopo_proprio};
use crate::nucleo::{Entrada, Fluxo, Nucleo, Pedido, Portas, Visual};

/// Prazo das chamadas do modo anônimo.
const PRAZO_ANONIMO: Duration = Duration::from_secs(5);
/// Prazo do "Marcar como lida".
const PRAZO_LIDA: Duration = Duration::from_secs(10);
/// Prazo de cada tentativa de abrir a conversa.
const PRAZO_ABRIR: Duration = Duration::from_secs(3);
/// Prazo do "Atender" e do "Recusar" da notificação da chamada.
const PRAZO_CHAMADA: Duration = Duration::from_secs(10);

/// O que o tray precisa da conta.
#[derive(Debug, Clone)]
pub struct Opcoes {
    /// O socket do `zap serve` da conta.
    pub socket: PathBuf,
    /// O `historico.db` da conta, lido em modo leitura.
    pub historico: PathBuf,
    /// A chave do histórico (ignorada se o arquivo ainda está em claro).
    pub chave: Chave,
    /// O binário do `zap-cliente`; sem ele, "Abrir zap" só registra o erro.
    pub cliente: Option<PathBuf>,
    /// O PNG que as notificações mostram (o [`crate::ICONE_BASE`] gravado num arquivo); no
    /// Windows, o ícone registrado com o AUMID dos toasts.
    pub icone_notificacao: PathBuf,
    /// O fuso do "Pausar até amanhã".
    pub fuso: TimeZone,
}

/// Falha que impede o tray de partir.
#[derive(Debug, thiserror::Error)]
pub enum ErroTray {
    /// A thread ou o runtime do D-Bus (no Windows, a thread da bandeja) não subiu.
    #[cfg_attr(unix, error("não foi possível iniciar a thread do D-Bus: {0}"))]
    #[cfg_attr(windows, error("não foi possível iniciar a thread da bandeja: {0}"))]
    Thread(#[source] io::Error),
    /// O ícone não entrou na bandeja (sem D-Bus de sessão ou sem `StatusNotifierWatcher`).
    #[cfg(unix)]
    #[error("não foi possível pôr o ícone na bandeja: {0}")]
    Bandeja(#[source] ksni::Error),
    /// O Windows recusou o ícone na área de notificação.
    #[cfg(windows)]
    #[error("não foi possível pôr o ícone na bandeja: {0}")]
    Bandeja(#[source] tray_icon::Error),
    /// A thread do D-Bus (no Windows, a da bandeja) parou antes de responder.
    #[cfg_attr(unix, error("a thread do D-Bus parou antes de pôr o ícone na bandeja"))]
    #[cfg_attr(windows, error("a thread da bandeja parou antes de pôr o ícone"))]
    DbusParou,
}

/// O nome da thread do ícone e das notificações.
#[cfg(unix)]
const THREAD_BANDEJA: &str = "zap-tray-dbus";
/// O nome da thread do ícone e das notificações.
#[cfg(windows)]
const THREAD_BANDEJA: &str = "zap-tray-win32";

/// O lado do laço do canal de comandos da thread da bandeja.
#[cfg(unix)]
type EnvioBandeja = UnboundedSender<ComandoBandeja>;
/// O lado do laço do canal de comandos da thread da bandeja.
#[cfg(windows)]
type EnvioBandeja = crate::bandeja_win::Envio;

/// Põe o ícone na bandeja e só volta quando o usuário escolhe "Sair do ícone".
///
/// # Errors
///
/// [`ErroTray::Thread`] quando a thread ou o runtime do D-Bus (no Windows, a thread da bandeja)
/// não sobe, [`ErroTray::Bandeja`] quando o ícone não entra na bandeja e [`ErroTray::DbusParou`]
/// quando essa thread cai na partida. Sem servidor de notificações, o tray roda sem elas.
pub fn rodar(opcoes: Opcoes) -> Result<(), ErroTray> {
    let (entradas, recebe) = mpsc::channel();
    #[cfg(unix)]
    let (bandeja, recebe_bandeja) = unbounded_channel();
    #[cfg(windows)]
    let (bandeja, recebe_bandeja) = crate::bandeja_win::canal();
    let (partida, recebe_partida) = mpsc::channel();
    let visual = Nucleo::new(true, opcoes.fuso.clone()).visual().clone();
    #[cfg(unix)]
    let icone = opcoes.icone_notificacao.display().to_string();
    #[cfg(windows)]
    let icone = opcoes.icone_notificacao.clone();
    let envio = entradas.clone();
    let thread_bandeja = thread::Builder::new()
        .name(THREAD_BANDEJA.to_owned())
        .spawn(move || atender_bandeja(visual, icone, envio, recebe_bandeja, &partida))
        .map_err(ErroTray::Thread)?;
    let com_avisos = recebe_partida.recv().map_err(|_| ErroTray::DbusParou)??;

    let (pedidos, recebe_pedidos) = mpsc::channel();
    let socket = Socket::new(&opcoes.socket);
    let envio = entradas.clone();
    thread::Builder::new()
        .name("zap-tray-socket".to_owned())
        .spawn(move || atender_pedidos(&socket, &recebe_pedidos, &envio))
        .map_err(ErroTray::Thread)?;

    let parada = Parada::new();
    let escuta = {
        let cliente = Cliente::new(&opcoes.socket);
        let parada = parada.clone();
        thread::Builder::new()
            .name("zap-tray-eventos".to_owned())
            .spawn(move || cliente.escutar(&parada, |n| repassar(n, &entradas)))
            .map_err(ErroTray::Thread)?
    };

    let mut portas = PortasReais {
        historico: opcoes.historico,
        chave: opcoes.chave,
        janela: Janela::new(opcoes.cliente, opcoes.socket, escopo_proprio()),
        desktop: DesktopReal::default(),
        pedidos,
        bandeja: bandeja.clone(),
    };
    laco(
        &mut Nucleo::new(com_avisos, opcoes.fuso),
        &recebe,
        &mut portas,
        Timestamp::now,
    );

    // A thread do socket termina sozinha quando o canal de pedidos fecha (com o `portas`).
    drop(portas);
    parada.parar();
    let _ = bandeja.send(ComandoBandeja::Encerrar);
    let _ = escuta.join();
    let _ = thread_bandeja.join();
    Ok(())
}

/// O que a thread da bandeja (a do D-Bus no Linux, a Win32 no Windows) recebe do laço.
#[derive(Debug)]
pub(crate) enum ComandoBandeja {
    Desenhar(Visual),
    Aviso(ComandoAviso),
    /// Tira o ícone da bandeja e encerra a thread.
    Encerrar,
}

/// Laço do núcleo: espera a próxima entrada até o prazo do núcleo, trata, vence o que venceu e
/// redesenha o que mudou. Volta no "Sair do ícone".
fn laco(
    nucleo: &mut Nucleo,
    entradas: &Receiver<Entrada>,
    portas: &mut impl Portas,
    mut relogio: impl FnMut() -> Timestamp,
) {
    let mut desenhado = nucleo.visual().clone();
    loop {
        let entrada = match nucleo.prazo() {
            Some(prazo) => {
                let falta = prazo.as_duration() - relogio().as_duration();
                match entradas.recv_timeout(Duration::try_from(falta).unwrap_or(Duration::ZERO)) {
                    Ok(entrada) => Some(entrada),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            None => match entradas.recv() {
                Ok(entrada) => Some(entrada),
                Err(_) => return,
            },
        };
        let agora = relogio();
        if let Some(entrada) = entrada
            && nucleo.tratar(entrada, agora, portas) == Fluxo::Sair
        {
            return;
        }
        nucleo.vencer(agora, portas);
        if nucleo.visual() != &desenhado {
            desenhado = nucleo.visual().clone();
            portas.desenhar(&desenhado);
        }
    }
}

/// Repassa ao laço o que a escuta do SSE entrega.
fn repassar(notificacao: Notificacao, entradas: &Sender<Entrada>) {
    let entrada = match notificacao {
        Notificacao::Conectado => Entrada::Conectado,
        Notificacao::Evento(evento) => Entrada::Evento(evento),
        Notificacao::EventoInvalido(erro) => {
            log::debug!("evento ignorado: {erro:?}");
            return;
        }
        Notificacao::Desconectado(erro) => {
            log::warn!("sem eventos do zap serve: {erro}");
            Entrada::Desconectado
        }
    };
    // O laço já saiu: o tray está fechando.
    let _ = entradas.send(entrada);
}

/// As chamadas do tray ao `zap serve`; os testes trocam por um dublê.
trait Servico {
    fn modo_anonimo(&self) -> Result<bool, ErroSock>;
    fn definir_modo_anonimo(&self, ligado: bool) -> Result<bool, ErroSock>;
    fn lida(&self, conversa: &str) -> Result<(), ErroSock>;
    fn abrir(&self, conversa: &str) -> Result<(), ErroSock>;
    fn atender_chamada(&self, id: &str) -> Result<(), ErroSock>;
    fn recusar_chamada(&self, id: &str) -> Result<(), ErroSock>;
}

/// O socket da conta, com um prazo para cada tipo de chamada.
struct Socket {
    anonimo: Cliente,
    lida: Cliente,
    abrir: Cliente,
    chamada: Cliente,
}

impl Socket {
    fn new(socket: &std::path::Path) -> Self {
        let cliente = Cliente::new(socket);
        Self {
            anonimo: cliente.clone().com_prazo(PRAZO_ANONIMO),
            lida: cliente.clone().com_prazo(PRAZO_LIDA),
            abrir: cliente.clone().com_prazo(PRAZO_ABRIR),
            chamada: cliente.com_prazo(PRAZO_CHAMADA),
        }
    }
}

impl Servico for Socket {
    fn modo_anonimo(&self) -> Result<bool, ErroSock> {
        self.anonimo.modo_anonimo()
    }

    fn definir_modo_anonimo(&self, ligado: bool) -> Result<bool, ErroSock> {
        self.anonimo.definir_modo_anonimo(ligado)
    }

    fn lida(&self, conversa: &str) -> Result<(), ErroSock> {
        self.lida.lida(conversa)
    }

    fn abrir(&self, conversa: &str) -> Result<(), ErroSock> {
        self.abrir.abrir(conversa)
    }

    fn atender_chamada(&self, id: &str) -> Result<(), ErroSock> {
        self.chamada
            .postar::<_, RespostaOk>("/chamadas/atender", &corpo_chamada(id))?;
        Ok(())
    }

    fn recusar_chamada(&self, id: &str) -> Result<(), ErroSock> {
        self.chamada
            .postar::<_, RespostaOk>("/chamadas/recusar", &corpo_chamada(id))?;
        Ok(())
    }
}

fn corpo_chamada(id: &str) -> CorpoChamada {
    CorpoChamada { id: id.to_owned() }
}

/// Faz os pedidos ao socket, um por vez, até o canal fechar; as respostas que o núcleo usa
/// voltam como [`Entrada`].
fn atender_pedidos(servico: &impl Servico, pedidos: &Receiver<Pedido>, entradas: &Sender<Entrada>) {
    for pedido in pedidos {
        let resposta = match pedido {
            Pedido::LerAnonimo => match servico.modo_anonimo() {
                Ok(ligado) => Some(Entrada::Anonimo(ligado)),
                Err(erro) => {
                    log::warn!("não foi possível ler o modo anônimo: {erro}");
                    None
                }
            },
            Pedido::DefinirAnonimo(ligado) => {
                if let Err(erro) = servico.definir_modo_anonimo(ligado) {
                    log::warn!("não foi possível trocar o modo anônimo: {erro}");
                }
                None
            }
            Pedido::Lida(conversa) => {
                if let Err(erro) = servico.lida(&conversa) {
                    log::warn!("não foi possível marcar como lida: {erro}");
                }
                None
            }
            Pedido::Abrir {
                conversa,
                tentativa,
            } => {
                let ok = servico.abrir(&conversa).is_ok();
                Some(Entrada::Aberta {
                    conversa,
                    tentativa,
                    ok,
                })
            }
            Pedido::Atender(id) => {
                if let Err(erro) = servico.atender_chamada(&id) {
                    log::warn!("não foi possível atender a chamada: {erro}");
                }
                None
            }
            Pedido::Recusar(id) => {
                if let Err(erro) = servico.recusar_chamada(&id) {
                    log::warn!("não foi possível recusar a chamada: {erro}");
                }
                None
            }
        };
        if let Some(entrada) = resposta {
            // O laço já saiu: o tray está fechando.
            let _ = entradas.send(entrada);
        }
    }
}

/// As portas de verdade do núcleo.
struct PortasReais {
    historico: PathBuf,
    chave: Chave,
    janela: Janela,
    desktop: DesktopReal,
    pedidos: Sender<Pedido>,
    bandeja: EnvioBandeja,
}

impl Portas for PortasReais {
    fn conversas(&mut self) -> Result<Vec<ResumoConversa>, ErroHistorico> {
        Historico::abrir_leitura(&self.historico, &self.chave)?.listar_conversas(false)
    }

    fn resumo(&mut self, jid: &str) -> Result<ResumoConversa, ErroHistorico> {
        Historico::abrir_leitura(&self.historico, &self.chave)?.resumo_de(jid)
    }

    fn notificar(&mut self, aviso: Aviso) {
        let _ = self
            .bandeja
            .send(ComandoBandeja::Aviso(ComandoAviso::Notificar(aviso)));
    }

    fn fechar_aviso(&mut self, conversa: &str) {
        let comando = ComandoAviso::Fechar(conversa.to_owned());
        let _ = self.bandeja.send(ComandoBandeja::Aviso(comando));
    }

    fn fechar_chamada(&mut self, id: &str) {
        let comando = ComandoAviso::FecharChamada(id.to_owned());
        let _ = self.bandeja.send(ComandoBandeja::Aviso(comando));
    }

    fn pedir(&mut self, pedido: Pedido) {
        let _ = self.pedidos.send(pedido);
    }

    fn mostrar_janela(&mut self, agora: Timestamp) {
        if let Err(erro) = self.janela.mostrar(&mut self.desktop, agora) {
            log::warn!("não foi possível abrir a janela: {erro}");
        }
    }

    fn desenhar(&mut self, visual: &Visual) {
        let _ = self.bandeja.send(ComandoBandeja::Desenhar(visual.clone()));
    }
}

/// A thread do D-Bus: põe o ícone, liga as notificações, avisa a partida e atende os comandos
/// do laço até o [`ComandoBandeja::Encerrar`].
#[cfg(unix)]
fn atender_bandeja(
    visual: Visual,
    icone: String,
    entradas: Sender<Entrada>,
    mut comandos: UnboundedReceiver<ComandoBandeja>,
    partida: &Sender<Result<bool, ErroTray>>,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(erro) => {
            let _ = partida.send(Err(ErroTray::Thread(erro)));
            return;
        }
    };
    runtime.block_on(async move {
        let bandeja = match Bandeja::new(visual, entradas.clone()).spawn().await {
            Ok(bandeja) => bandeja,
            Err(erro) => {
                let _ = partida.send(Err(ErroTray::Bandeja(erro)));
                return;
            }
        };
        let (avisos, recebe_avisos) = unbounded_channel();
        let com_avisos = match Notificador::conectar(icone).await {
            Ok(notificador) => {
                tokio::spawn(async move {
                    if let Err(erro) = notificador.atender(recebe_avisos, entradas).await {
                        log::warn!("notificações indisponíveis: {erro}");
                    }
                });
                true
            }
            Err(erro) => {
                log::warn!("notificações indisponíveis: {erro}");
                false
            }
        };
        let _ = partida.send(Ok(com_avisos));
        while let Some(comando) = comandos.recv().await {
            match comando {
                ComandoBandeja::Desenhar(visual) => {
                    bandeja.update(|b: &mut Bandeja| b.mostrar(visual)).await;
                }
                ComandoBandeja::Aviso(aviso) => {
                    let _ = avisos.send(aviso);
                }
                ComandoBandeja::Encerrar => break,
            }
        }
        bandeja.shutdown().await;
    });
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use jiff::SignedDuration;
    use zap_api::{Evento, SoJid};
    use zap_historico::{Conversa, Mensagem};

    use super::*;
    use crate::icones::Icone;
    use crate::nucleo::ItemMenu;

    #[derive(Default)]
    struct PortasFalsas {
        conversas: Vec<ResumoConversa>,
        desenhos: Vec<Visual>,
    }

    impl Portas for PortasFalsas {
        fn conversas(&mut self) -> Result<Vec<ResumoConversa>, ErroHistorico> {
            Ok(self.conversas.clone())
        }

        fn resumo(&mut self, _jid: &str) -> Result<ResumoConversa, ErroHistorico> {
            Err(ErroHistorico::NaoEncontrado)
        }

        fn notificar(&mut self, _aviso: Aviso) {}

        fn fechar_aviso(&mut self, _conversa: &str) {}

        fn fechar_chamada(&mut self, _id: &str) {}

        fn pedir(&mut self, _pedido: Pedido) {}

        fn mostrar_janela(&mut self, _agora: Timestamp) {}

        fn desenhar(&mut self, visual: &Visual) {
            self.desenhos.push(visual.clone());
        }
    }

    #[test]
    fn laco_desenha_so_o_que_mudou_e_sai_no_menu() {
        let (envio, recebe) = mpsc::channel();
        envio.send(Entrada::Conectado).expect("envio");
        let evento = Evento::Conversa(SoJid::default());
        envio.send(Entrada::Evento(evento)).expect("envio");
        envio.send(Entrada::Menu(ItemMenu::Sair)).expect("envio");
        let mut portas = PortasFalsas {
            conversas: vec![ResumoConversa {
                jid: "a@s.whatsapp.net".to_owned(),
                nao_lidas: 4,
                ..ResumoConversa::default()
            }],
            ..PortasFalsas::default()
        };
        // Cada leitura do relógio anda 1 s: a contagem pedida na conexão vence na volta seguinte.
        let inicio: Timestamp = "2026-12-13T15:00:00Z".parse().expect("instante");
        let leituras = Cell::new(0);
        let relogio = || {
            leituras.set(leituras.get() + 1);
            inicio + SignedDuration::from_secs(leituras.get())
        };
        laco(
            &mut Nucleo::new(true, TimeZone::UTC),
            &recebe,
            &mut portas,
            relogio,
        );
        assert_eq!(portas.desenhos.len(), 1, "só a contagem mudou o visual");
        assert_eq!(portas.desenhos[0].icone, Icone::Contador(4));
        assert_eq!(portas.desenhos[0].info, "4 não lidas em 1 conversa");
    }

    #[test]
    fn laco_termina_quando_as_entradas_fecham() {
        let (envio, recebe) = mpsc::channel();
        drop(envio);
        let mut portas = PortasFalsas::default();
        let agora: Timestamp = "2026-12-13T15:00:00Z".parse().expect("instante");
        laco(
            &mut Nucleo::new(true, TimeZone::UTC),
            &recebe,
            &mut portas,
            || agora,
        );
        assert!(portas.desenhos.is_empty());
    }

    /// O socket de mentira: guarda as chamadas e falha as que estão em `falhas`.
    #[derive(Default)]
    struct ServicoFalso {
        chamadas: RefCell<Vec<String>>,
        falhas: Vec<&'static str>,
    }

    impl ServicoFalso {
        fn registrar(&self, chamada: String, nome: &str) -> Result<(), ErroSock> {
            self.chamadas.borrow_mut().push(chamada);
            if self.falhas.contains(&nome) {
                Err(ErroSock::Servidor {
                    status: 500,
                    erro: "falhou".to_owned(),
                })
            } else {
                Ok(())
            }
        }
    }

    impl Servico for ServicoFalso {
        fn modo_anonimo(&self) -> Result<bool, ErroSock> {
            self.registrar("GET /anonimo".to_owned(), "anonimo")
                .map(|()| true)
        }

        fn definir_modo_anonimo(&self, ligado: bool) -> Result<bool, ErroSock> {
            self.registrar(format!("POST /anonimo {ligado}"), "definir")
                .map(|()| ligado)
        }

        fn lida(&self, conversa: &str) -> Result<(), ErroSock> {
            self.registrar(format!("POST /lida {conversa}"), "lida")
        }

        fn abrir(&self, conversa: &str) -> Result<(), ErroSock> {
            self.registrar(format!("POST /abrir {conversa}"), "abrir")
        }

        fn atender_chamada(&self, id: &str) -> Result<(), ErroSock> {
            self.registrar(format!("POST /chamadas/atender {id}"), "atender")
        }

        fn recusar_chamada(&self, id: &str) -> Result<(), ErroSock> {
            self.registrar(format!("POST /chamadas/recusar {id}"), "recusar")
        }
    }

    fn atender(servico: &ServicoFalso, lista: Vec<Pedido>) -> Vec<Entrada> {
        let (pedidos, recebe_pedidos) = mpsc::channel();
        for pedido in lista {
            pedidos.send(pedido).expect("pedido");
        }
        drop(pedidos);
        let (entradas, recebe) = mpsc::channel();
        atender_pedidos(servico, &recebe_pedidos, &entradas);
        recebe.try_iter().collect()
    }

    #[test]
    fn cada_pedido_chama_a_rota_do_socket() {
        let servico = ServicoFalso::default();
        let entradas = atender(
            &servico,
            vec![
                Pedido::LerAnonimo,
                Pedido::DefinirAnonimo(true),
                Pedido::Lida("g@g.us".to_owned()),
                Pedido::Abrir {
                    conversa: "g@g.us".to_owned(),
                    tentativa: 2,
                },
            ],
        );
        assert_eq!(
            *servico.chamadas.borrow(),
            [
                "GET /anonimo",
                "POST /anonimo true",
                "POST /lida g@g.us",
                "POST /abrir g@g.us",
            ]
        );
        assert!(matches!(entradas[0], Entrada::Anonimo(true)));
        assert!(matches!(
            &entradas[1],
            Entrada::Aberta { conversa, tentativa: 2, ok: true } if conversa == "g@g.us"
        ));
        assert_eq!(
            entradas.len(),
            2,
            "trocar o modo e marcar como lida não respondem"
        );
    }

    #[test]
    fn aviso_chamada_acoes_viram_as_rotas_da_chamada() {
        let servico = ServicoFalso {
            falhas: vec!["atender"],
            ..ServicoFalso::default()
        };
        let entradas = atender(
            &servico,
            vec![
                Pedido::Atender("C1".to_owned()),
                Pedido::Recusar("C2".to_owned()),
            ],
        );
        assert_eq!(
            *servico.chamadas.borrow(),
            ["POST /chamadas/atender C1", "POST /chamadas/recusar C2"],
            "a falha de uma não impede a outra"
        );
        assert!(entradas.is_empty());
    }

    #[test]
    fn falha_no_socket_nao_inventa_resposta() {
        let servico = ServicoFalso {
            falhas: vec!["anonimo", "abrir"],
            ..ServicoFalso::default()
        };
        let entradas = atender(
            &servico,
            vec![
                Pedido::LerAnonimo,
                Pedido::Abrir {
                    conversa: "g@g.us".to_owned(),
                    tentativa: 0,
                },
            ],
        );
        assert_eq!(entradas.len(), 1);
        assert!(matches!(
            entradas[0],
            Entrada::Aberta {
                tentativa: 0,
                ok: false,
                ..
            }
        ));
    }

    #[test]
    fn contador_le_o_historico_cifrado_em_modo_leitura() {
        let pasta = tempfile::tempdir().expect("pasta");
        let caminho = pasta.path().join("historico.db");
        let chave = Chave::de_bytes([7; 32]);
        let historico = Historico::abrir(&caminho, &chave).expect("histórico");
        historico
            .salvar_conversa(&Conversa {
                jid: "a@s.whatsapp.net".to_owned(),
                nome: "Ana".to_owned(),
                ..Conversa::default()
            })
            .expect("conversa");
        for id in ["M1", "M2"] {
            historico
                .salvar_mensagem(&Mensagem {
                    conversa: "a@s.whatsapp.net".to_owned(),
                    id: id.to_owned(),
                    remetente: "a@s.whatsapp.net".to_owned(),
                    em: 1_765_638_000,
                    tipo: "texto".to_owned(),
                    texto: "oi".to_owned(),
                    ..Mensagem::default()
                })
                .expect("mensagem");
        }
        let (pedidos, _recebe_pedidos) = mpsc::channel();
        #[cfg(unix)]
        let (bandeja, _recebe_bandeja) = unbounded_channel();
        #[cfg(windows)]
        let (bandeja, _recebe_bandeja) = crate::bandeja_win::canal();
        let mut portas = PortasReais {
            historico: caminho,
            chave,
            janela: Janela::new(None, PathBuf::from("/run/zap.sock"), None),
            desktop: DesktopReal::default(),
            pedidos,
            bandeja,
        };
        let conversas = portas.conversas().expect("conversas");
        assert_eq!(conversas.len(), 1);
        assert_eq!(
            (conversas[0].nome.as_str(), conversas[0].nao_lidas),
            ("Ana", 2)
        );
        assert_eq!(
            portas.resumo("a@s.whatsapp.net").expect("resumo").nao_lidas,
            2
        );
        // O serve continua com o banco aberto para escrita enquanto o tray lê.
        drop(historico);
    }
}
