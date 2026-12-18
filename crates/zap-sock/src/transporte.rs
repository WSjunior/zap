//! Conexão com o socket, espera pelo serviço e prazo da chamada, sobre traits que os testes
//! trocam por conexão em memória e relógio falso.
//!
//! A espera repete só a conexão, a cada 200 ms, e nunca o pedido; depois que o pedido sai,
//! qualquer falha volta ao chamador.

use std::io::{self, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use crate::erro::ErroSock;
use crate::escuta::Parada;
use crate::fluxo::{self, Fluxo};
use crate::http::{self, Pedido, Resposta};

/// Intervalo entre as tentativas de conexão durante a espera.
pub(crate) const INTERVALO_ESPERA: Duration = Duration::from_millis(200);
/// Prazo de cada tentativa de conexão.
pub(crate) const PRAZO_CONEXAO: Duration = Duration::from_secs(1);

/// O que chega à espera de uma tentativa de conexão.
#[derive(Debug)]
pub(crate) enum Chegada<T> {
    /// A tentativa terminou, com a conexão ou com o erro.
    Conexao(io::Result<T>),
    /// O prazo da tentativa venceu antes.
    Prazo,
    /// A escuta foi parada.
    Parada,
}

/// Derruba uma conexão de outra thread (o `shutdown` do socket).
pub(crate) struct Desligador(Box<dyn Fn() + Send>);

/// Relógio do sistema.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct RelogioSistema;

/// Conector do serviço da conta: o socket Unix, ou a porta local no Windows.
#[derive(Debug, Clone)]
pub(crate) struct ConectorConta {
    pub(crate) caminho: PathBuf,
}

/// Conexão que respeita um limite absoluto: cada leitura e escrita recebe como prazo o que
/// falta até ele, e o limite vencido falha com `TimedOut`. Assim o prazo vale para a chamada
/// inteira, e não para cada leitura (um servidor que goteja bytes não o estende).
struct ComPrazo<'r, C, R> {
    conexao: C,
    relogio: &'r R,
    limite: Instant,
}

/// Relógio da espera e do prazo.
pub(crate) trait Relogio {
    fn agora(&self) -> Instant;
    fn dormir(&self, duracao: Duration);
    /// Espera a próxima chegada até `prazo`; sem chegada a tempo, [`Chegada::Prazo`]. `avisar`
    /// é o lado de envio do mesmo canal, pelo qual o relógio falso entrega o prazo vencido.
    fn aguardar<T: Send + 'static>(
        &self,
        chegada: &Receiver<Chegada<T>>,
        avisar: &Sender<Chegada<T>>,
        prazo: Duration,
    ) -> Chegada<T>;
}

/// Conexão aberta com o serviço.
pub(crate) trait Conexao: Read + Write {
    /// Prazo da próxima leitura ou escrita; `None` = sem prazo.
    ///
    /// # Errors
    ///
    /// Erro do sistema ao trocar o prazo do socket.
    fn definir_prazo(&mut self, prazo: Option<Duration>) -> io::Result<()>;

    /// Função que derruba a conexão de outra thread, soltando a leitura bloqueada nela.
    ///
    /// # Errors
    ///
    /// Erro do sistema ao duplicar o descritor do socket.
    fn desligador(&self) -> io::Result<Desligador>;
}

/// Abre conexões com o serviço.
/// Clonável e `Send`: cada tentativa roda numa thread auxiliar com uma cópia.
pub(crate) trait Conector: Clone + Send + 'static {
    type Conexao: Conexao + Send + 'static;
    /// Caminho do socket, para a mensagem de erro.
    fn endereco(&self) -> &Path;
    /// Uma tentativa de conexão.
    ///
    /// # Errors
    ///
    /// Erro do sistema ao conectar (socket ausente, órfão, sem permissão).
    fn conectar(&self) -> io::Result<Self::Conexao>;
}

impl Relogio for RelogioSistema {
    fn agora(&self) -> Instant {
        Instant::now()
    }

    fn dormir(&self, duracao: Duration) {
        std::thread::sleep(duracao);
    }

    fn aguardar<T: Send + 'static>(
        &self,
        chegada: &Receiver<Chegada<T>>,
        _avisar: &Sender<Chegada<T>>,
        prazo: Duration,
    ) -> Chegada<T> {
        match chegada.recv_timeout(prazo) {
            Ok(chegou) => chegou,
            Err(RecvTimeoutError::Timeout) => Chegada::Prazo,
            // Quem espera guarda o `avisar`: o canal só se desconecta se a thread auxiliar
            // morrer sem responder.
            Err(RecvTimeoutError::Disconnected) => Chegada::Conexao(Err(io::Error::other(
                "a tentativa de conexão terminou sem resposta",
            ))),
        }
    }
}

impl Desligador {
    pub(crate) fn new(desligar: impl Fn() + Send + 'static) -> Self {
        Self(Box::new(desligar))
    }

    pub(crate) fn desligar(&self) {
        (self.0)();
    }
}

impl std::fmt::Debug for Desligador {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Desligador")
    }
}

impl Conexao for Fluxo {
    fn definir_prazo(&mut self, prazo: Option<Duration>) -> io::Result<()> {
        self.set_read_timeout(prazo)?;
        self.set_write_timeout(prazo)
    }

    fn desligador(&self) -> io::Result<Desligador> {
        let copia = self.try_clone()?;
        Ok(Desligador::new(move || {
            // Só falha com a conexão já fechada (`ENOTCONN`), que é o efeito pedido.
            let _ = copia.shutdown(std::net::Shutdown::Both);
        }))
    }
}

impl Conector for ConectorConta {
    type Conexao = Fluxo;

    fn endereco(&self) -> &Path {
        &self.caminho
    }

    fn conectar(&self) -> io::Result<Fluxo> {
        fluxo::conectar(&self.caminho)
    }
}

impl<C: Conexao, R: Relogio> ComPrazo<'_, C, R> {
    /// Dá à próxima operação o prazo que falta até o limite.
    fn armar(&mut self) -> io::Result<()> {
        let restante = self.limite.saturating_duration_since(self.relogio.agora());
        if restante.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.conexao.definir_prazo(Some(restante))
    }
}

impl<C: Conexao, R: Relogio> Read for ComPrazo<'_, C, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.armar()?;
        self.conexao.read(buf)
    }
}

impl<C: Conexao, R: Relogio> Write for ComPrazo<'_, C, R> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.armar()?;
        self.conexao.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.armar()?;
        self.conexao.flush()
    }
}

/// Espera o serviço atender e faz um pedido, lendo a resposta inteira dentro do `prazo`.
///
/// O prazo começa a contar depois da conexão. Só a conexão se repete: a falha depois de o
/// pedido sair volta como erro, sem nova tentativa.
///
/// # Errors
///
/// [`ErroSock::ServicoFora`] da espera; [`ErroSock::Prazo`] quando a resposta não chega
/// inteira no prazo; [`ErroSock::Conexao`] para conexão que cai ou resposta que não é HTTP.
pub(crate) fn pedir<K: Conector, R: Relogio>(
    conector: &K,
    relogio: &R,
    espera: Duration,
    prazo: Duration,
    pedido: &Pedido<'_>,
) -> Result<Resposta, ErroSock> {
    let conexao = esperar_conexao(conector, relogio, espera)?;
    let com_prazo = ComPrazo {
        conexao,
        limite: relogio.agora() + prazo,
        relogio,
    };
    let mut fluxo = BufReader::new(com_prazo);
    http::escrever_pedido(fluxo.get_mut(), pedido)
        .and_then(|()| http::ler_resposta(&mut fluxo))
        .map_err(|erro| erro_de_io(erro, prazo))
}

/// Tenta conectar até dar certo ou até a `espera` acabar, a cada [`INTERVALO_ESPERA`]. Com
/// espera zero, tenta uma vez.
///
/// # Errors
///
/// [`ErroSock::ServicoFora`] com o erro da última tentativa.
pub(crate) fn esperar_conexao<K: Conector, R: Relogio>(
    conector: &K,
    relogio: &R,
    espera: Duration,
) -> Result<K::Conexao, ErroSock> {
    let limite = relogio.agora() + espera;
    loop {
        match conectar_com_prazo(conector, relogio, None) {
            Ok(conexao) => return Ok(conexao),
            Err(origem) if relogio.agora() >= limite => {
                return Err(ErroSock::ServicoFora {
                    socket: conector.endereco().display().to_string(),
                    origem,
                });
            }
            Err(_) => relogio.dormir(INTERVALO_ESPERA),
        }
    }
}

/// Uma tentativa de conexão com [`PRAZO_CONEXAO`], numa thread auxiliar: o `connect` da std
/// não tem prazo e pode bloquear com a fila do servidor cheia, e o `connect` não bloqueante
/// pediria `unsafe`. Com `parada`, a [`Parada::parar`] também solta a espera. A thread que
/// ainda estiver presa termina sozinha quando o `connect` voltar, e a conexão que chegar tarde
/// se fecha.
///
/// # Errors
///
/// O erro da tentativa; `TimedOut` quando o prazo vence; `Interrupted` quando a escuta para.
pub(crate) fn conectar_com_prazo<K: Conector, R: Relogio>(
    conector: &K,
    relogio: &R,
    parada: Option<&Parada>,
) -> io::Result<K::Conexao> {
    let (avisar, chegada) = mpsc::channel();
    let copia = conector.clone();
    let aviso = avisar.clone();
    thread::Builder::new()
        .name("zap-sock-conexao".to_owned())
        .spawn(move || {
            // Quem esperava pode ter desistido; a conexão tardia se fecha ao sair daqui.
            let _ = aviso.send(Chegada::Conexao(copia.conectar()));
        })?;
    if let Some(parada) = parada {
        let aviso = avisar.clone();
        let desligador = Desligador::new(move || {
            // A espera pode já ter acabado.
            let _ = aviso.send(Chegada::Parada);
        });
        if !parada.registrar(desligador) {
            return Err(io::ErrorKind::Interrupted.into());
        }
    }
    let chegou = relogio.aguardar(&chegada, &avisar, PRAZO_CONEXAO);
    if let Some(parada) = parada {
        parada.esquecer();
    }
    match chegou {
        Chegada::Conexao(resultado) => resultado,
        Chegada::Prazo => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!(
                "o socket não aceitou a conexão em {} s",
                PRAZO_CONEXAO.as_secs()
            ),
        )),
        Chegada::Parada => Err(io::ErrorKind::Interrupted.into()),
    }
}

/// Erro de I/O depois da conexão: o prazo vencido vira [`ErroSock::Prazo`].
pub(crate) fn erro_de_io(erro: io::Error, prazo: Duration) -> ErroSock {
    match erro.kind() {
        // O `SO_RCVTIMEO` vencido chega como `WouldBlock` no Linux.
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => ErroSock::Prazo { prazo },
        _ => ErroSock::Conexao(erro),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::thread;

    use super::*;
    use crate::falsos::{Comportamento, ConectorFalso, Falha, RelogioFalso, resposta_ok};

    #[test]
    fn espera_zero_tenta_uma_vez() {
        let relogio = RelogioFalso::default();
        let conector = ConectorFalso::new(&relogio, vec![]);
        let erro = esperar_conexao(&conector, &relogio, Duration::ZERO).unwrap_err();
        assert!(matches!(erro, ErroSock::ServicoFora { .. }), "{erro:?}");
        assert_eq!(conector.tentativas(), 1);
        assert_eq!(relogio.dormidas(), vec![]);
    }

    #[test]
    fn espera_tenta_a_cada_200_ms_ate_o_teto() {
        let relogio = RelogioFalso::default();
        let conector = ConectorFalso::new(&relogio, vec![]);
        let erro = esperar_conexao(&conector, &relogio, Duration::from_millis(500)).unwrap_err();
        assert!(matches!(erro, ErroSock::ServicoFora { .. }), "{erro:?}");
        // Tentativas em 0, 200, 400 e 600 ms; a de 600 ms já passou do teto.
        assert_eq!(conector.tentativas(), 4);
        assert_eq!(relogio.dormidas(), vec![INTERVALO_ESPERA; 3]);
    }

    #[test]
    fn pedido_sai_uma_vez_quando_o_servico_sobe_durante_a_espera() {
        let relogio = RelogioFalso::default();
        let conector = ConectorFalso::new(
            &relogio,
            vec![
                Err(Falha::Recusa(io::ErrorKind::NotFound)),
                Err(Falha::Recusa(io::ErrorKind::ConnectionRefused)),
                Ok((resposta_ok(r#"{"conectado":true}"#), Comportamento::Normal)),
            ],
        );
        let resposta = pedir(
            &conector,
            &relogio,
            Duration::from_secs(3),
            Duration::from_secs(60),
            &Pedido::get("/status"),
        )
        .unwrap();
        assert_eq!(resposta.status, 200);
        assert_eq!(resposta.corpo, br#"{"conectado":true}"#);
        assert_eq!(conector.tentativas(), 3);
        assert_eq!(conector.pedidos_recebidos("GET /status "), 1);
    }

    #[test]
    fn falha_depois_do_pedido_nao_repete_o_pedido() {
        let relogio = RelogioFalso::default();
        // O serviço aceita a conexão e fecha sem responder; a espera ainda teria tempo.
        let conector = ConectorFalso::new(&relogio, vec![Ok((Vec::new(), Comportamento::Normal))]);
        let erro = pedir(
            &conector,
            &relogio,
            Duration::from_secs(3),
            Duration::from_secs(60),
            &Pedido::post("/enviar", "application/json", b"{}"),
        )
        .unwrap_err();
        assert!(matches!(erro, ErroSock::Conexao(_)), "{erro:?}");
        assert_eq!(conector.tentativas(), 1);
        assert_eq!(conector.pedidos_recebidos("POST /enviar "), 1);
    }

    #[test]
    fn servico_travado_estoura_o_prazo_da_chamada() {
        let relogio = RelogioFalso::default();
        let conector = ConectorFalso::new(&relogio, vec![Ok((Vec::new(), Comportamento::Travado))]);
        let erro = pedir(
            &conector,
            &relogio,
            Duration::ZERO,
            Duration::from_secs(60),
            &Pedido::get("/status"),
        )
        .unwrap_err();
        assert!(
            matches!(erro, ErroSock::Prazo { prazo } if prazo == Duration::from_secs(60)),
            "{erro:?}"
        );
        assert_eq!(conector.prazos()[0], Some(Duration::from_secs(60)));
    }

    #[test]
    fn prazo_vale_para_a_chamada_inteira_e_nao_para_cada_leitura() {
        let relogio = RelogioFalso::default();
        // Cada leitura entrega um byte e gasta 25 s: nenhuma leitura isolada passa de 60 s.
        let conector = ConectorFalso::new(
            &relogio,
            vec![Ok((
                resposta_ok(r#"{"conectado":true}"#),
                Comportamento::Gotejando(Duration::from_secs(25)),
            ))],
        );
        let erro = pedir(
            &conector,
            &relogio,
            Duration::ZERO,
            Duration::from_secs(60),
            &Pedido::get("/status"),
        )
        .unwrap_err();
        assert!(matches!(erro, ErroSock::Prazo { .. }), "{erro:?}");
        let prazos = conector.prazos();
        assert!(
            prazos.contains(&Some(Duration::from_secs(10))),
            "a última leitura recebe só o que falta: {prazos:?}"
        );
    }

    #[test]
    fn tentativa_de_conexao_travada_desiste_em_1_s() {
        let relogio = RelogioFalso::default();
        let (entrou, _entrada) = mpsc::channel();
        let (soltar, travada) = mpsc::channel::<()>();
        let conector = ConectorFalso::new(
            &relogio,
            vec![Err(Falha::Trava {
                entrou,
                soltar: travada,
                estourar: true,
            })],
        );
        let (fim, resultado) = mpsc::channel();
        let (c, r) = (conector.clone(), relogio.clone());
        thread::spawn(move || {
            let _ = fim.send(esperar_conexao(&c, &r, Duration::ZERO).map(drop));
        });
        let erro = resultado
            .recv_timeout(Duration::from_secs(10))
            .expect("a tentativa travada deveria desistir no prazo")
            .unwrap_err();
        assert!(
            matches!(&erro, ErroSock::ServicoFora { origem, .. } if origem.kind() == io::ErrorKind::TimedOut),
            "{erro:?}"
        );
        assert_eq!(relogio.decorrido(), PRAZO_CONEXAO);
        drop(soltar);
    }
}
