//! Escuta dos eventos SSE de `GET /eventos`, com reconexão a cada 5 s e parada.
//!
//! O caminho é `/eventos`, que o serviço atende (contrato 3 do plano).

use std::io::{self, BufRead, BufReader, Read};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use zap_api::{ErroEvento, Evento};

use crate::cliente::conferir_status;
use crate::erro::ErroSock;
use crate::http::{self, Corpo, Pedido, Resposta};
use crate::sse::LeitorSse;
use crate::transporte::{Conector, Conexao, Desligador, Relogio, conectar_com_prazo};

/// Pausa entre uma queda do fluxo e a nova tentativa.
pub const INTERVALO_RECONEXAO: Duration = Duration::from_secs(5);
/// Teto de uma linha do fluxo: 8 MiB.
const LIMITE_LINHA: u64 = 8 << 20;
/// Teto do corpo de uma resposta de erro à assinatura.
const LIMITE_CORPO_ERRO: u64 = 64 << 10;

/// O que a escuta entrega, na ordem em que acontece.
#[derive(Debug)]
pub enum Notificacao {
    /// O fluxo abriu. Chega a cada conexão: o tray recarrega a contagem, e o cliente GPUI, a
    /// partir da segunda, recarrega o que pode ter perdido na queda.
    Conectado,
    /// Evento do serviço.
    Evento(Evento),
    /// Bloco que o [`Evento::ler`] recusou (nome que este cliente não conhece ou payload fora
    /// do formato). A escuta continua.
    EventoInvalido(ErroEvento),
    /// O fluxo não abriu ou caiu; a próxima tentativa é em [`INTERVALO_RECONEXAO`].
    Desconectado(ErroSock),
}

/// Sinal para parar uma escuta de outra thread: [`Parada::parar`] solta a leitura bloqueada e
/// a pausa entre tentativas, e a [`crate::Cliente::escutar`] volta logo.
#[derive(Debug, Clone, Default)]
pub struct Parada {
    interno: Arc<Interno>,
}

#[derive(Debug, Default)]
struct Interno {
    estado: Mutex<Estado>,
    sinal: Condvar,
}

#[derive(Debug, Default)]
struct Estado {
    parada: bool,
    /// Desliga a conexão aberta da escuta, enquanto houver uma.
    desligador: Option<Desligador>,
}

impl Parada {
    /// Sinal ainda não disparado.
    pub fn new() -> Self {
        Self::default()
    }

    /// Para a escuta: derruba a conexão aberta e interrompe a pausa. Chamar de novo não muda
    /// nada.
    pub fn parar(&self) {
        let mut estado = self.travar();
        estado.parada = true;
        if let Some(desligador) = estado.desligador.take() {
            desligador.desligar();
        }
        self.interno.sinal.notify_all();
    }

    /// Se [`Parada::parar`] já foi chamada.
    pub fn parou(&self) -> bool {
        self.travar().parada
    }

    /// Espera `duracao` ou até a parada, o que vier antes; diz se parou.
    pub(crate) fn aguardar(&self, duracao: Duration) -> bool {
        let estado = self.travar();
        let (estado, _) = self
            .interno
            .sinal
            .wait_timeout_while(estado, duracao, |estado| !estado.parada)
            .unwrap_or_else(PoisonError::into_inner);
        estado.parada
    }

    /// Guarda o desligador da conexão aberta; já parada, desliga na hora e devolve `false`.
    pub(crate) fn registrar(&self, desligador: Desligador) -> bool {
        let mut estado = self.travar();
        if estado.parada {
            desligador.desligar();
            return false;
        }
        estado.desligador = Some(desligador);
        true
    }

    pub(crate) fn esquecer(&self) {
        self.travar().desligador = None;
    }

    fn travar(&self) -> MutexGuard<'_, Estado> {
        // Nenhum trecho com a trava entra em pânico; mesmo assim, a trava envenenada não
        // impede de parar.
        self.interno
            .estado
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// Escuta até a `parada`, com a pausa entre tentativas na própria parada.
pub(crate) fn escutar<K: Conector, R: Relogio>(
    conector: &K,
    relogio: &R,
    parada: &Parada,
    ao_notificar: impl FnMut(Notificacao),
) {
    escutar_com(
        conector,
        relogio,
        parada,
        |duracao| {
            parada.aguardar(duracao);
        },
        ao_notificar,
    );
}

/// O laço da escuta, com a pausa injetada (os testes não esperam 5 s).
fn escutar_com<K: Conector, R: Relogio>(
    conector: &K,
    relogio: &R,
    parada: &Parada,
    mut pausar: impl FnMut(Duration),
    mut ao_notificar: impl FnMut(Notificacao),
) {
    while !parada.parou() {
        let fim = escutar_uma_vez(conector, relogio, parada, &mut ao_notificar);
        parada.esquecer();
        if parada.parou() {
            return;
        }
        let erro = match fim {
            Ok(()) => ErroSock::Conexao(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "o zap serve fechou o fluxo de eventos",
            )),
            Err(erro) => erro,
        };
        ao_notificar(Notificacao::Desconectado(erro));
        if parada.parou() {
            return;
        }
        pausar(INTERVALO_RECONEXAO);
    }
}

/// Uma assinatura: conecta, pede `/eventos` e entrega os eventos até o fluxo acabar (`Ok`) ou
/// falhar.
fn escutar_uma_vez<K: Conector, R: Relogio>(
    conector: &K,
    relogio: &R,
    parada: &Parada,
    ao_notificar: &mut impl FnMut(Notificacao),
) -> Result<(), ErroSock> {
    let mut conexao = conectar_com_prazo(conector, relogio, Some(parada)).map_err(|origem| {
        ErroSock::ServicoFora {
            socket: conector.endereco().display().to_string(),
            origem,
        }
    })?;
    if !parada.registrar(conexao.desligador().map_err(ErroSock::Conexao)?) {
        return Ok(());
    }
    // Fluxo contínuo: sem prazo de leitura.
    conexao.definir_prazo(None).map_err(ErroSock::Conexao)?;
    http::escrever_pedido(&mut conexao, &Pedido::get("/eventos")).map_err(ErroSock::Conexao)?;
    let mut leitor = BufReader::new(conexao);
    let cabecalho = http::ler_cabecalho(&mut leitor).map_err(ErroSock::Conexao)?;
    let corpo = Corpo::new(leitor, cabecalho.enquadramento);
    if !(200..300).contains(&cabecalho.status) {
        let mut bruto = Vec::new();
        corpo
            .take(LIMITE_CORPO_ERRO)
            .read_to_end(&mut bruto)
            .map_err(ErroSock::Conexao)?;
        // Status fora de 2xx: o `conferir_status` sempre devolve o `Err`.
        return conferir_status(Resposta {
            status: cabecalho.status,
            corpo: bruto,
        })
        .map(drop);
    }
    ao_notificar(Notificacao::Conectado);
    let mut linhas = BufReader::new(corpo);
    let mut sse = LeitorSse::default();
    while let Some(linha) = ler_linha(&mut linhas).map_err(ErroSock::Conexao)? {
        if let Some(bloco) = sse.linha(&linha) {
            ao_notificar(match Evento::ler(&bloco.nome, &bloco.dados) {
                Ok(evento) => Notificacao::Evento(evento),
                Err(erro) => Notificacao::EventoInvalido(erro),
            });
        }
    }
    Ok(())
}

/// Próxima linha do fluxo, com o `\n`; `None` no fim do fluxo.
fn ler_linha(leitor: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut linha = Vec::new();
    leitor
        .by_ref()
        .take(LIMITE_LINHA)
        .read_until(b'\n', &mut linha)?;
    if linha.is_empty() {
        return Ok(None);
    }
    if linha.last() != Some(&b'\n') && linha.len() as u64 == LIMITE_LINHA {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "linha do fluxo de eventos acima do teto",
        ));
    }
    String::from_utf8(linha)
        .map(Some)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "evento que não é UTF-8"))
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::thread;

    use zap_api::SoJid;

    use super::*;
    use crate::falsos::{
        Comportamento, ConectorFalso, Falha, RelogioFalso, resposta, resposta_sse,
    };

    /// Resumo de cada notificação, para comparar a sequência.
    fn resumo(notificacao: &Notificacao) -> String {
        match notificacao {
            Notificacao::Conectado => "conectado".to_owned(),
            Notificacao::Evento(evento) => {
                format!("{} {}", evento.nome(), evento.dados().unwrap())
            }
            Notificacao::EventoInvalido(erro) => format!("inválido: {erro}"),
            Notificacao::Desconectado(ErroSock::ServicoFora { .. }) => "fora".to_owned(),
            Notificacao::Desconectado(erro) => format!("caiu: {erro}"),
        }
    }

    /// Escuta com o roteiro e para na `paradas`-ésima pausa; devolve as notificações e as
    /// pausas pedidas.
    fn escutar_roteiro(conector: &ConectorFalso, paradas: usize) -> (Vec<String>, Vec<Duration>) {
        let relogio = RelogioFalso::default();
        let parada = Parada::new();
        let mut pausas = Vec::new();
        let mut notificacoes = Vec::new();
        escutar_com(
            conector,
            &relogio,
            &parada,
            |duracao| {
                pausas.push(duracao);
                if pausas.len() == paradas {
                    parada.parar();
                }
            },
            |n| notificacoes.push(resumo(&n)),
        );
        (notificacoes, pausas)
    }

    #[test]
    fn escuta_entrega_os_eventos_e_reconecta_a_cada_5_s() {
        let relogio = RelogioFalso::default();
        let conector = ConectorFalso::new(
            &relogio,
            vec![Ok((
                resposta_sse(&[
                    ": conectado\n\n",
                    "event: abrir\ndata: {\"jid\":\"g@g.us\"}\n\n",
                    ": ping\n\nevent: recarregar\ndata: {}\n\n",
                ]),
                Comportamento::Normal,
            ))],
        );
        let (notificacoes, pausas) = escutar_roteiro(&conector, 2);
        assert_eq!(
            notificacoes,
            vec![
                "conectado".to_owned(),
                r#"abrir {"jid":"g@g.us"}"#.to_owned(),
                "recarregar {}".to_owned(),
                "caiu: falha na conversa com o zap serve: o zap serve fechou o fluxo de eventos"
                    .to_owned(),
                "fora".to_owned(),
            ]
        );
        assert_eq!(pausas, vec![INTERVALO_RECONEXAO; 2]);
        assert_eq!(conector.tentativas(), 2);
        assert!(conector.escrito().starts_with("GET /eventos HTTP/1.1\r\n"));
    }

    #[test]
    fn evento_desconhecido_nao_derruba_a_escuta() {
        let relogio = RelogioFalso::default();
        let conector = ConectorFalso::new(
            &relogio,
            vec![Ok((
                resposta_sse(&["event: novo\ndata: {}\n\nevent: abrir\ndata: {\"jid\":\"x\"}\n\n"]),
                Comportamento::Normal,
            ))],
        );
        let (notificacoes, _) = escutar_roteiro(&conector, 1);
        assert_eq!(notificacoes[1], "inválido: evento SSE desconhecido: novo");
        assert_eq!(notificacoes[2], r#"abrir {"jid":"x"}"#);
        assert_eq!(
            Evento::ler("abrir", r#"{"jid":"x"}"#).unwrap(),
            Evento::Abrir(SoJid {
                jid: "x".to_owned()
            })
        );
    }

    #[test]
    fn assinatura_recusada_vira_desconectado_com_a_mensagem() {
        let relogio = RelogioFalso::default();
        let conector = ConectorFalso::new(
            &relogio,
            vec![Ok((
                resposta(503, r#"{"erro":"sem hub"}"#),
                Comportamento::Normal,
            ))],
        );
        let (notificacoes, _) = escutar_roteiro(&conector, 1);
        assert_eq!(notificacoes, vec!["caiu: sem hub".to_owned()]);
    }

    #[test]
    fn escuta_parada_antes_de_comecar_nao_conecta() {
        let relogio = RelogioFalso::default();
        let conector = ConectorFalso::new(&relogio, vec![]);
        let parada = Parada::new();
        parada.parar();
        let mut notificacoes = 0;
        escutar_com(&conector, &relogio, &parada, |_| {}, |_| notificacoes += 1);
        assert_eq!(conector.tentativas(), 0);
        assert_eq!(notificacoes, 0);
    }

    #[test]
    fn parar_solta_a_pausa_de_outra_thread() {
        let parada = Parada::new();
        let (pronto, recebido) = mpsc::channel();
        let outra = parada.clone();
        let espera = thread::spawn(move || {
            let parou = outra.aguardar(Duration::from_secs(3600));
            pronto.send(parou).unwrap();
        });
        parada.parar();
        assert_eq!(recebido.recv_timeout(Duration::from_secs(10)), Ok(true));
        espera.join().unwrap();
    }

    #[test]
    fn parar_solta_a_tentativa_de_conexao_travada() {
        let relogio = RelogioFalso::default();
        let (entrou, entrada) = mpsc::channel();
        let (soltar, travada) = mpsc::channel::<()>();
        let conector = ConectorFalso::new(
            &relogio,
            vec![Err(Falha::Trava {
                entrou,
                soltar: travada,
                estourar: false,
            })],
        );
        let parada = Parada::new();
        let (fim, terminou) = mpsc::channel();
        let (c, r, p) = (conector.clone(), relogio.clone(), parada.clone());
        thread::spawn(move || {
            let mut notificacoes = 0;
            escutar_com(&c, &r, &p, |_| {}, |_| notificacoes += 1);
            let _ = fim.send(notificacoes);
        });
        entrada
            .recv_timeout(Duration::from_secs(10))
            .expect("a escuta deveria tentar conectar");
        parada.parar();
        assert_eq!(
            terminou.recv_timeout(Duration::from_secs(10)),
            Ok(0),
            "a parada deveria soltar a tentativa de conexão travada"
        );
        drop(soltar);
    }
}
