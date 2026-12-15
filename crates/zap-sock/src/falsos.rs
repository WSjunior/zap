//! Dublês dos testes: relógio falso e conexões em memória com roteiro.
//!
//! Tudo é `Send`: a conexão com prazo roda a tentativa numa thread auxiliar.

use std::collections::VecDeque;
use std::io::{self, Cursor, Read, Write};
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::transporte::{Chegada, Conector, Conexao, Desligador, Relogio};

/// Teto real da espera por uma chegada no relógio falso: só protege o teste de travar se o
/// dublê não responder nem travar como combinado.
const TETO_REAL: Duration = Duration::from_secs(10);

/// Como a conexão falsa entrega a resposta.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Comportamento {
    /// Entrega tudo sem gastar tempo.
    Normal,
    /// Nunca responde: cada leitura gasta o prazo inteiro e falha como o `SO_RCVTIMEO`.
    Travado,
    /// Entrega um byte por leitura, gastando o passo em cada uma.
    Gotejando(Duration),
}

/// Tentativa de conexão que não dá certo.
#[derive(Debug)]
pub(crate) enum Falha {
    /// Recusa na hora, com o erro do sistema.
    Recusa(io::ErrorKind),
    /// Trava a tentativa até o teste fechar o lado de envio de `soltar`, avisando `entrou` ao
    /// travar. Com `estourar`, o relógio falso vence o prazo da conexão nessa hora.
    Trava {
        entrou: Sender<()>,
        soltar: Receiver<()>,
        estourar: bool,
    },
}

/// Um item do roteiro do [`ConectorFalso`]: a resposta da conexão aceita e como ela é
/// entregue, ou a falha da tentativa.
pub(crate) type Passo = Result<(Vec<u8>, Comportamento), Falha>;

/// Relógio que só anda quando alguém dorme ou quando um dublê gasta tempo.
#[derive(Clone)]
pub(crate) struct RelogioFalso {
    inicio: Instant,
    estado: Arc<Mutex<EstadoRelogio>>,
}

#[derive(Default)]
struct EstadoRelogio {
    decorrido: Duration,
    dormidas: Vec<Duration>,
    /// Entrega o prazo vencido à espera armada em [`Relogio::aguardar`].
    estouro: Option<Box<dyn FnOnce() + Send>>,
    /// Uma conexão travou e pediu o estouro antes de a espera se armar.
    estouro_pendente: bool,
}

/// Conector que segue um roteiro: cada tentativa consome um item; sem itens, recusa.
#[derive(Clone)]
pub(crate) struct ConectorFalso {
    relogio: RelogioFalso,
    roteiro: Arc<Mutex<VecDeque<Passo>>>,
    tentativas: Arc<Mutex<usize>>,
    saidas: Arc<Mutex<Vec<u8>>>,
    prazos: Arc<Mutex<Vec<Option<Duration>>>>,
}

/// Conexão em memória: lê a resposta do roteiro e guarda o que o cliente escreveu.
pub(crate) struct ConexaoFalsa {
    relogio: RelogioFalso,
    entrada: Cursor<Vec<u8>>,
    comportamento: Comportamento,
    prazo: Option<Duration>,
    saidas: Arc<Mutex<Vec<u8>>>,
    prazos: Arc<Mutex<Vec<Option<Duration>>>>,
}

impl Default for RelogioFalso {
    fn default() -> Self {
        Self {
            inicio: Instant::now(),
            estado: Arc::default(),
        }
    }
}

impl RelogioFalso {
    pub(crate) fn andar(&self, duracao: Duration) {
        travar(&self.estado).decorrido += duracao;
    }

    pub(crate) fn decorrido(&self) -> Duration {
        travar(&self.estado).decorrido
    }

    pub(crate) fn dormidas(&self) -> Vec<Duration> {
        travar(&self.estado).dormidas.clone()
    }

    /// Vence o prazo da espera armada, ou da próxima a se armar.
    fn estourar_prazo(&self) {
        let estouro = {
            let mut estado = travar(&self.estado);
            let estouro = estado.estouro.take();
            estado.estouro_pendente = estouro.is_none();
            estouro
        };
        if let Some(estouro) = estouro {
            estouro();
        }
    }
}

impl ConectorFalso {
    pub(crate) fn new(relogio: &RelogioFalso, roteiro: Vec<Passo>) -> Self {
        Self {
            relogio: relogio.clone(),
            roteiro: Arc::new(Mutex::new(roteiro.into())),
            tentativas: Arc::default(),
            saidas: Arc::default(),
            prazos: Arc::default(),
        }
    }

    pub(crate) fn tentativas(&self) -> usize {
        *travar(&self.tentativas)
    }

    /// Quantas vezes o texto aparece no que o cliente escreveu em todas as conexões.
    pub(crate) fn pedidos_recebidos(&self, inicio: &str) -> usize {
        self.escrito().matches(inicio).count()
    }

    pub(crate) fn escrito(&self) -> String {
        String::from_utf8_lossy(&travar(&self.saidas)).into_owned()
    }

    /// Prazos que o cliente definiu, em ordem, em todas as conexões.
    pub(crate) fn prazos(&self) -> Vec<Option<Duration>> {
        travar(&self.prazos).clone()
    }
}

impl std::fmt::Debug for RelogioFalso {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelogioFalso")
            .field("decorrido", &self.decorrido())
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for ConectorFalso {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConectorFalso")
            .field("tentativas", &self.tentativas())
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for ConexaoFalsa {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConexaoFalsa")
            .field("comportamento", &self.comportamento)
            .finish_non_exhaustive()
    }
}

impl Relogio for RelogioFalso {
    fn agora(&self) -> Instant {
        self.inicio + self.decorrido()
    }

    fn dormir(&self, duracao: Duration) {
        travar(&self.estado).dormidas.push(duracao);
        self.andar(duracao);
    }

    /// Não espera tempo de verdade: o prazo só vence quando uma conexão falsa trava com
    /// `estourar`, e então o relógio anda o prazo inteiro.
    fn aguardar<T: Send + 'static>(
        &self,
        chegada: &Receiver<Chegada<T>>,
        avisar: &Sender<Chegada<T>>,
        prazo: Duration,
    ) -> Chegada<T> {
        let relogio = self.clone();
        let aviso = avisar.clone();
        let estouro: Box<dyn FnOnce() + Send> = Box::new(move || {
            relogio.andar(prazo);
            // A espera pode já ter acabado por outra chegada.
            let _ = aviso.send(Chegada::Prazo);
        });
        let agora = {
            let mut estado = travar(&self.estado);
            if std::mem::take(&mut estado.estouro_pendente) {
                Some(estouro)
            } else {
                estado.estouro = Some(estouro);
                None
            }
        };
        if let Some(estouro) = agora {
            estouro();
        }
        let resultado = chegada
            .recv_timeout(TETO_REAL)
            .expect("a conexão falsa nem respondeu nem travou");
        travar(&self.estado).estouro = None;
        resultado
    }
}

impl Conector for ConectorFalso {
    type Conexao = ConexaoFalsa;

    fn endereco(&self) -> &Path {
        Path::new("memória")
    }

    fn conectar(&self) -> io::Result<ConexaoFalsa> {
        *travar(&self.tentativas) += 1;
        let item = travar(&self.roteiro)
            .pop_front()
            .unwrap_or(Err(Falha::Recusa(io::ErrorKind::ConnectionRefused)));
        let (resposta, comportamento) = match item {
            Ok(aceita) => aceita,
            Err(Falha::Recusa(erro)) => return Err(erro.into()),
            Err(Falha::Trava {
                entrou,
                soltar,
                estourar,
            }) => {
                if estourar {
                    self.relogio.estourar_prazo();
                }
                // O teste pode não acompanhar a entrada.
                let _ = entrou.send(());
                // Volta quando o teste solta ou descarta o lado de envio.
                let _ = soltar.recv();
                return Err(io::ErrorKind::ConnectionRefused.into());
            }
        };
        Ok(ConexaoFalsa {
            relogio: self.relogio.clone(),
            entrada: Cursor::new(resposta),
            comportamento,
            prazo: None,
            saidas: Arc::clone(&self.saidas),
            prazos: Arc::clone(&self.prazos),
        })
    }
}

impl Read for ConexaoFalsa {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.comportamento {
            Comportamento::Normal => self.entrada.read(buf),
            Comportamento::Travado => {
                let prazo = self
                    .prazo
                    .expect("leitura sem prazo num servidor travado esperaria para sempre");
                self.relogio.andar(prazo);
                Err(io::ErrorKind::WouldBlock.into())
            }
            Comportamento::Gotejando(passo) => {
                if let Some(prazo) = self.prazo
                    && passo > prazo
                {
                    self.relogio.andar(prazo);
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                self.relogio.andar(passo);
                let fim = buf.len().min(1);
                self.entrada.read(&mut buf[..fim])
            }
        }
    }
}

impl Write for ConexaoFalsa {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        travar(&self.saidas).extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Conexao for ConexaoFalsa {
    fn definir_prazo(&mut self, prazo: Option<Duration>) -> io::Result<()> {
        self.prazo = prazo;
        travar(&self.prazos).push(prazo);
        Ok(())
    }

    fn desligador(&self) -> io::Result<Desligador> {
        // A leitura em memória nunca bloqueia: não há o que soltar.
        Ok(Desligador::new(|| {}))
    }
}

/// Trava ignorando o envenenamento: o teste que entrou em pânico já falhou.
fn travar<T>(trava: &Mutex<T>) -> MutexGuard<'_, T> {
    trava.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Resposta 200 com corpo JSON e `Content-Length`.
pub(crate) fn resposta_ok(json: &str) -> Vec<u8> {
    resposta(200, json)
}

/// Resposta com status e corpo JSON e `Content-Length`.
pub(crate) fn resposta(status: u16, json: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{json}",
        json.len()
    )
    .into_bytes()
}

/// Resposta SSE `chunked`, um pedaço por item, terminada pelo pedaço vazio.
pub(crate) fn resposta_sse(pedacos: &[&str]) -> Vec<u8> {
    let mut bruta = String::from(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n",
    );
    for pedaco in pedacos {
        bruta.push_str(&format!("{:x}\r\n{pedaco}\r\n", pedaco.len()));
    }
    bruta.push_str("0\r\n\r\n");
    bruta.into_bytes()
}
