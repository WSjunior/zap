//! Apoio dos testes: a CLI rodada com a entrada, as saídas, o ambiente e o socket em memória; e,
//! para o `serve` e o `pair`, o motor falso, que não fala com o WhatsApp, e a fábrica que o
//! entrega no lugar do [`crate::motor::WhatsApp`].

use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::watch;

use zap_api::{EstadoConexao, RespostaEnvio, ResumoEnvios};
use zap_historico::Chave;
use zap_motor::ErroInicio;
use zap_motor_contrato::{ErroMotor, Motor, async_trait};
use zap_motor_falso::MotorFalso;
use zap_sock::ErroSock;

use crate::cli::{Contexto, ErroCli, executar};
use crate::motor::FabricaMotor;
use crate::ponte::Ponte;
use crate::socket::Socket;

/// O resultado de uma execução da CLI.
#[derive(Debug)]
pub(crate) struct Execucao {
    pub(crate) codigo: i32,
    pub(crate) saida: String,
    pub(crate) erro: String,
}

/// O socket das contas em memória: guarda cada pedido e responde como o serviço aceitando, ou
/// como o serviço fora do ar.
#[derive(Default)]
pub(crate) struct SocketFalso {
    pub(crate) envios: Mutex<Vec<(PathBuf, zap_api::PedidoEnvio)>>,
    pub(crate) estatisticas: Mutex<Vec<PathBuf>>,
    /// O que o `/api/estado` responde em qualquer conta.
    pub(crate) estado: EstadoConexao,
    /// O que ele responde antes disso, uma resposta por leitura.
    pub(crate) estados: Mutex<VecDeque<EstadoConexao>>,
    /// Quantas vezes o QR code foi pedido.
    pub(crate) pedidos_qr: Mutex<usize>,
    /// Sem serviço: toda chamada falha como o socket sem ninguém.
    pub(crate) fora: bool,
}

/// Roda a CLI com `argumentos` (sem o nome do programa), a `entrada`, as variáveis de `ambiente`
/// e o `socket`.
pub(crate) fn rodar(
    argumentos: &[&str],
    entrada: &str,
    ambiente: &[(&str, &str)],
    socket: &dyn Socket,
) -> Execucao {
    rodar_em(argumentos, entrada, ambiente, socket, &|_| {
        Err("sem systemd no teste".to_owned())
    })
}

/// Como [`rodar`], sem entrada e com o `systemctl` do teste.
pub(crate) fn rodar_com_systemctl(
    argumentos: &[&str],
    ambiente: &[(&str, &str)],
    socket: &dyn Socket,
    systemctl: &dyn Fn(&[&str]) -> Result<(), String>,
) -> Execucao {
    rodar_em(argumentos, "", ambiente, socket, systemctl)
}

fn rodar_em(
    argumentos: &[&str],
    entrada: &str,
    ambiente: &[(&str, &str)],
    socket: &dyn Socket,
    systemctl: &dyn Fn(&[&str]) -> Result<(), String>,
) -> Execucao {
    let argumentos: Vec<String> = std::iter::once("zap")
        .chain(argumentos.iter().copied())
        .map(str::to_owned)
        .collect();
    let variaveis: HashMap<String, String> = ambiente
        .iter()
        .map(|(nome, valor)| ((*nome).to_owned(), (*valor).to_owned()))
        .collect();
    let ler = |nome: &str| variaveis.get(nome).cloned();
    let (mut entrada, mut saida, mut erro) = (entrada.as_bytes(), Vec::new(), Vec::new());
    let mut ctx = Contexto {
        entrada: &mut entrada,
        saida: &mut saida,
        erro: &mut erro,
        ambiente: &ler,
        socket,
        systemctl,
        executavel: None,
    };
    let codigo = executar(&argumentos, &mut ctx);
    Execucao {
        codigo,
        saida: String::from_utf8(saida).expect("saída em UTF-8"),
        erro: String::from_utf8(erro).expect("erro em UTF-8"),
    }
}

fn servico_fora(socket: &Path) -> ErroSock {
    ErroSock::ServicoFora {
        socket: socket.display().to_string(),
        origem: io::Error::from(io::ErrorKind::NotFound),
    }
}

impl Socket for SocketFalso {
    fn enviar(
        &self,
        socket: &Path,
        _espera: Duration,
        pedido: &zap_api::PedidoEnvio,
    ) -> Result<RespostaEnvio, ErroSock> {
        if self.fora {
            return Err(servico_fora(socket));
        }
        self.envios
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((socket.to_path_buf(), pedido.clone()));
        Ok(RespostaEnvio {
            id: "TESTE1".to_owned(),
            em: "2026-10-07T12:00:00Z".to_owned(),
        })
    }

    fn estado(&self, socket: &Path, _espera: Duration) -> Result<EstadoConexao, ErroSock> {
        if self.fora {
            return Err(servico_fora(socket));
        }
        let seguinte = self
            .estados
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front();
        Ok(seguinte.unwrap_or_else(|| self.estado.clone()))
    }

    fn pedir_qr(&self, _socket: &Path) -> Result<(), ErroSock> {
        *self
            .pedidos_qr
            .lock()
            .unwrap_or_else(PoisonError::into_inner) += 1;
        Ok(())
    }

    fn estatisticas(&self, socket: &Path) -> Result<ResumoEnvios, ErroSock> {
        if self.fora {
            return Err(servico_fora(socket));
        }
        self.estatisticas
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(socket.to_path_buf());
        Ok(ResumoEnvios {
            ultimo_erro: "<falha> & cia".to_owned(),
            ..ResumoEnvios::default()
        })
    }
}

/// Cria o histórico em `banco`, com a chave em `data` (a pasta do `--data` do teste), e grava uma
/// mensagem de texto `id` na `conversa`.
pub(crate) fn historico_com(banco: &Path, data: &Path, conversa: &str, id: &str, texto: &str) {
    if let Some(pasta) = banco.parent() {
        std::fs::create_dir_all(pasta).expect("pasta da conta");
    }
    let chave = Chave::carregar_ou_criar(&data.join("chave"), banco).expect("chave");
    zap_historico::Historico::abrir(banco, &chave)
        .expect("histórico")
        .salvar_mensagem(&zap_historico::Mensagem {
            conversa: conversa.to_owned(),
            id: id.to_owned(),
            tipo: "texto".to_owned(),
            texto: texto.to_owned(),
            em: 100,
            ..zap_historico::Mensagem::default()
        })
        .expect("salvar mensagem");
}

/// Entrega o [`MotorFalso`] do teste e guarda a [`Ponte`] que o comando montou, para o teste
/// mandar eventos por ela; registra se o comando conectou e desconectou o motor e se a sessão
/// ainda estava na pasta ao desconectar.
pub(crate) struct FabricaFalsa {
    pub(crate) motor: Arc<MotorFalso>,
    ponte: watch::Sender<Option<Arc<Ponte>>>,
    segurar: AtomicBool,
    /// A conta sem sessão: só o [`FabricaMotor::iniciar`] a abre.
    sem_sessao: bool,
    aberturas: AtomicUsize,
    desconectado: AtomicBool,
    pasta: Mutex<Option<PathBuf>>,
    sessao_ao_desconectar: Mutex<Option<bool>>,
}

impl FabricaFalsa {
    pub(crate) fn nova(motor: MotorFalso) -> Self {
        Self {
            motor: Arc::new(motor),
            ponte: watch::Sender::new(None),
            segurar: AtomicBool::new(false),
            sem_sessao: false,
            aberturas: AtomicUsize::new(0),
            desconectado: AtomicBool::new(false),
            pasta: Mutex::new(None),
            sessao_ao_desconectar: Mutex::new(None),
        }
    }

    /// A conta sem sessão, que o `serve` não abre sem parear.
    pub(crate) fn sem_sessao() -> Self {
        Self {
            sem_sessao: true,
            ..Self::nova(MotorFalso::default())
        }
    }

    /// A conta sem sessão que responde ao pareamento com `codigo`.
    pub(crate) fn pareando(codigo: Result<String, ErroMotor>) -> Self {
        let motor = MotorFalso::default();
        motor.programar("parear_por_codigo", codigo);
        Self {
            sem_sessao: true,
            ..Self::nova(motor)
        }
    }

    /// A abertura do motor não termina nunca, depois de entregar a ponte (a sessão presa no
    /// disco).
    pub(crate) fn segurando_a_abertura(self) -> Self {
        self.segurar.store(true, Ordering::SeqCst);
        self
    }

    /// A ponte que o comando passou ao motor, quando ele abrir o motor.
    pub(crate) async fn ponte(&self) -> Arc<Ponte> {
        let mut receptor = self.ponte.subscribe();
        let ponte = receptor
            .wait_for(Option::is_some)
            .await
            .expect("a fábrica vive no teste");
        ponte.clone().expect("ponte entregue")
    }

    /// Quantas vezes o comando abriu o motor.
    pub(crate) fn aberturas(&self) -> usize {
        self.aberturas.load(Ordering::SeqCst)
    }

    /// Se o comando desconectou o motor.
    pub(crate) fn desconectado(&self) -> bool {
        self.desconectado.load(Ordering::SeqCst)
    }

    /// Se o `sessao.db` ainda estava na pasta da conta quando o comando desconectou o motor.
    pub(crate) fn sessao_ao_desconectar(&self) -> Option<bool> {
        *self
            .sessao_ao_desconectar
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Abre o motor falso em `pasta`, como a [`crate::motor::WhatsApp`].
    async fn abrir(&self, pasta: &Path, ponte: Arc<Ponte>) -> Arc<dyn Motor> {
        self.ponte.send_replace(Some(ponte));
        self.aberturas.fetch_add(1, Ordering::SeqCst);
        self.desconectado.store(false, Ordering::SeqCst);
        if self.segurar.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        *self.pasta.lock().unwrap_or_else(PoisonError::into_inner) = Some(pasta.to_path_buf());
        self.motor.clone()
    }
}

#[async_trait]
impl FabricaMotor for FabricaFalsa {
    async fn iniciar(
        &self,
        pasta: &Path,
        _chave: &Chave,
        ponte: Arc<Ponte>,
    ) -> Result<Arc<dyn Motor>, ErroCli> {
        Ok(self.abrir(pasta, ponte).await)
    }

    async fn iniciar_pareado(
        &self,
        pasta: &Path,
        _chave: &Chave,
        ponte: Arc<Ponte>,
    ) -> Result<Arc<dyn Motor>, ErroCli> {
        if self.sem_sessao {
            return Err(ErroCli::Inicio(ErroInicio::SemSessao));
        }
        Ok(self.abrir(pasta, ponte).await)
    }

    async fn desconectar(&self) {
        let pasta = self
            .pasta
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        *self
            .sessao_ao_desconectar
            .lock()
            .unwrap_or_else(PoisonError::into_inner) =
            pasta.map(|pasta| pasta.join("sessao.db").exists());
        self.desconectado.store(true, Ordering::SeqCst);
    }
}
