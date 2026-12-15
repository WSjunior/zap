//! As ligações da conta de agente: o agente fala pela ponte de áudio do socket.
//!
//! - `GET /agente/chamada` é um WebSocket, um agente por vez (o segundo recebe 409). Enquanto ele
//!   está conectado, a conta atende as chamadas de voz 1:1 do dono e dos autorizados; as outras
//!   ela recusa, e elas ficam perdidas.
//! - Texto do zap para o agente: `{"tipo":"chamada","id","com","direcao","motivo"}` quando a
//!   chamada recebida é atendida ou a feita é atendida pelo dono, e `{"tipo":"fim","id","motivo"}`
//!   (`desligou`, `queda` ou `agente`) quando ela acaba.
//! - Binário nos dois sentidos: PCM s16le mono a 16 kHz. O zap manda quadros de 1920 bytes
//!   (60 ms); do agente aceita qualquer tamanho par, remonta em quadros de 960 amostras e, sem
//!   quadro no tique de 60 ms, manda silêncio ao motor.
//! - Texto do agente: `{"tipo":"desligar","id"}`.
//! - WebSocket fechado com chamada em andamento: a conta desliga, e o registro fica com a duração.
//!
//! `POST /agente/ligar {motivo}` liga para o dono e responde no atendimento, na recusa ou no prazo;
//! `POST /agente/chamadas/transcricao {id, itens}` guarda a transcrição de uma chamada.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{MethodRouter, get};
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, mpsc};
use tokio::time::{Instant, MissedTickBehavior};

use zap_api::{EstadoChamada, Evento, ItemTranscricao};
use zap_audio::Enquadrador;
use zap_historico::{ErroHistorico, SituacaoChamada};
use zap_motor_contrato::{
    AMOSTRAS_POR_QUADRO, CanaisAudio, ChamadaRecebida, MotivoFim, PEDACOS_NO_ALTO_FALANTE,
    async_trait,
};

use super::{Agente, falhar, ler, ok, responder};
use crate::chamadas::{Chamadas, Entrada, ErroChamada, Ligacao, PontaAudio, ResultadoLigacao};
use crate::erro::ErroServico;
use crate::servico::Servico;
use crate::servidor::Saida;
use crate::servidor::pedido::Pedido;

/// O caminho do WebSocket da ponte de áudio.
pub(crate) const CAMINHO_CHAMADA: &str = "/agente/chamada";

/// O ritmo do microfone do motor: um quadro de 960 amostras a cada 60 ms.
const TIQUE: Duration = Duration::from_millis(60);

/// Quadros do agente guardados antes de descartar os mais antigos (300 ms).
const QUADROS_DO_AGENTE: usize = 5;

/// Quadros de áudio esperando o WebSocket; cheio, o quadro novo se perde.
const AUDIO_NA_FILA: usize = 16;

/// Erro de `/agente/ligar` sem agente no WebSocket.
const DESCONECTADO: &str = "agente_desconectado";

/// A ponte de áudio da conta de agente: a [`PontaAudio`] das chamadas dela. Clonar compartilha
/// o mesmo estado.
#[derive(Clone)]
pub struct PonteChamadas {
    nucleo: Arc<Nucleo>,
}

struct Nucleo {
    servico: Servico,
    conexao: Mutex<Option<Conexao>>,
    proxima: AtomicU64,
    /// O motivo da ligação que o agente pediu, até o `abrir` dela.
    motivo: Mutex<Option<String>>,
    /// Um `/agente/ligar` por vez, para o motivo ir à ligação certa.
    ligando: tokio::sync::Mutex<()>,
}

/// O agente conectado no WebSocket.
struct Conexao {
    numero: u64,
    /// Os textos para o agente; nunca se perdem.
    controle: mpsc::UnboundedSender<Message>,
    /// O áudio para o agente; com a fila cheia, o quadro se perde.
    audio: mpsc::Sender<Message>,
    chamada: Option<NaPonte>,
}

/// A chamada que passa pela ponte.
struct NaPonte {
    /// Sabido quando a chamada começa ([`PontaAudio::iniciada`]).
    id: Option<String>,
    com: String,
    de_mim: bool,
    motivo: Option<String>,
    /// O que o agente mandou, em quadros para o motor.
    do_agente: Arc<Mutex<Enquadrador>>,
    /// O agente já recebeu o texto `chamada`: o áudio passa a ir para ele.
    anunciada: Arc<AtomicBool>,
    /// O agente pediu para desligar.
    pelo_agente: bool,
    parar: Arc<Notify>,
}

/// O que o zap manda em texto ao agente.
#[derive(Serialize)]
#[serde(tag = "tipo", rename_all = "snake_case")]
enum ParaAgente<'a> {
    Chamada {
        id: &'a str,
        com: &'a str,
        direcao: &'a str,
        motivo: Option<&'a str>,
    },
    Fim {
        id: &'a str,
        motivo: &'a str,
    },
}

/// O que o agente manda em texto.
#[derive(Deserialize)]
#[serde(tag = "tipo", rename_all = "snake_case")]
enum DoAgente {
    Desligar { id: String },
}

/// O corpo de `POST /agente/ligar`.
#[derive(Deserialize, Default)]
#[serde(default)]
struct CorpoLigar {
    motivo: String,
}

/// A resposta de `POST /agente/ligar`.
#[derive(Serialize)]
struct RespostaLigar {
    resultado: &'static str,
    id: String,
}

/// O corpo de `POST /agente/chamadas/transcricao`.
#[derive(Deserialize, Default)]
#[serde(default)]
struct CorpoTranscricao {
    id: String,
    itens: Vec<ItemTranscricao>,
}

/// As chamadas da conta de agente e a ponte delas, para as rotas.
#[derive(Clone)]
pub(crate) struct Ligacoes {
    pub(crate) chamadas: Chamadas,
    pub(crate) ponte: PonteChamadas,
}

impl PonteChamadas {
    /// A ponte da conta de agente do `servico` (com a política da conta).
    pub fn nova(servico: Servico) -> Self {
        Self {
            nucleo: Arc::new(Nucleo {
                servico,
                conexao: Mutex::new(None),
                proxima: AtomicU64::new(1),
                motivo: Mutex::new(None),
                ligando: tokio::sync::Mutex::new(()),
            }),
        }
    }

    /// Se há agente no WebSocket.
    pub fn conectado(&self) -> bool {
        self.travar().is_some()
    }

    /// Fim do serviço: fecha o WebSocket do agente, depois do que já estava na fila dele.
    pub fn fechar(&self) {
        if let Some(conexao) = self.travar().as_ref() {
            let _ = conexao.controle.send(Message::Close(None));
        }
    }

    /// Liga para `dono` com o `motivo` que vai ao agente no texto `chamada`.
    async fn ligar(
        &self,
        chamadas: &Chamadas,
        dono: &str,
        motivo: String,
    ) -> Result<Ligacao, ErroChamada> {
        let _vez = self.nucleo.ligando.lock().await;
        if !self.conectado() {
            return Err(ErroChamada::SemAudio(DESCONECTADO.to_owned()));
        }
        *travar(&self.nucleo.motivo) = Some(motivo).filter(|m| !m.is_empty());
        let ligacao = chamadas.ligar(dono).await;
        // Sobra quando o ligar falhou antes de abrir o áudio.
        travar(&self.nucleo.motivo).take();
        ligacao
    }

    /// Reserva a vaga do agente: o número da conexão e as filas para o WebSocket.
    fn reservar(
        &self,
    ) -> Option<(
        u64,
        mpsc::UnboundedReceiver<Message>,
        mpsc::Receiver<Message>,
    )> {
        let mut conexao = self.travar();
        if conexao.is_some() {
            return None;
        }
        let numero = self.nucleo.proxima.fetch_add(1, Ordering::Relaxed);
        let (controle, controle_rx) = mpsc::unbounded_channel();
        let (audio, audio_rx) = mpsc::channel(AUDIO_NA_FILA);
        *conexao = Some(Conexao {
            numero,
            controle,
            audio,
            chamada: None,
        });
        Some((numero, controle_rx, audio_rx))
    }

    /// A conexão `numero` caiu: solta a vaga e devolve a chamada que passava por ela.
    fn soltar(&self, numero: u64) -> Option<NaPonte> {
        let mut conexao = self.travar();
        if conexao.as_ref().is_some_and(|c| c.numero == numero) {
            let chamada = conexao.take().and_then(|c| c.chamada);
            if let Some(chamada) = &chamada {
                chamada.parar.notify_one();
            }
            chamada
        } else {
            None
        }
    }

    /// PCM do agente: s16le, qualquer tamanho par.
    fn recebeu_audio(&self, numero: u64, dados: &[u8]) {
        if !dados.len().is_multiple_of(2) {
            log::debug!("ponte de áudio: bloco de {} bytes descartado", dados.len());
            return;
        }
        let destino = self
            .travar()
            .as_ref()
            .filter(|c| c.numero == numero)
            .and_then(|c| c.chamada.as_ref())
            .map(|ch| Arc::clone(&ch.do_agente));
        if let Some(destino) = destino {
            let amostras: Vec<i16> = dados
                .as_chunks::<2>()
                .0
                .iter()
                .map(|par| i16::from_le_bytes(*par))
                .collect();
            travar(&destino).empurrar(&amostras);
        }
    }

    /// O agente pediu para desligar a chamada `id`: devolve se ela é a que passa pela ponte.
    fn pediu_desligar(&self, numero: u64, id: &str) -> bool {
        let mut conexao = self.travar();
        let chamada = conexao
            .as_mut()
            .filter(|c| c.numero == numero)
            .and_then(|c| c.chamada.as_mut())
            .filter(|ch| ch.id.as_deref() == Some(id));
        match chamada {
            Some(chamada) => {
                chamada.pelo_agente = true;
                true
            }
            None => false,
        }
    }

    /// Manda ao agente o texto `chamada`, uma vez, e passa a mandar o áudio.
    fn anunciar(controle: &mpsc::UnboundedSender<Message>, chamada: &NaPonte) {
        let Some(id) = chamada.id.as_deref() else {
            return;
        };
        if chamada.anunciada.load(Ordering::Relaxed) {
            return;
        }
        let texto = ParaAgente::Chamada {
            id,
            com: &chamada.com,
            direcao: if chamada.de_mim { "saida" } else { "entrada" },
            motivo: chamada.motivo.as_deref(),
        };
        if let Ok(texto) = serde_json::to_string(&texto) {
            let _ = controle.send(Message::Text(texto.into()));
        }
        chamada.anunciada.store(true, Ordering::Relaxed);
    }

    fn travar(&self) -> MutexGuard<'_, Option<Conexao>> {
        travar(&self.nucleo.conexao)
    }
}

#[async_trait]
impl PontaAudio for PonteChamadas {
    async fn entrada(&self, chamada: &ChamadaRecebida, com: &str) -> Entrada {
        if chamada.video || chamada.grupo || !self.conectado() {
            return Entrada::Recusar;
        }
        // Relida a cada chamada; o `@lid` sem número não é conversa autorizada.
        match self.nucleo.servico.politica().await {
            Some(politica) if politica.autoriza_conversa(com) => Entrada::Atender,
            _ => Entrada::Recusar,
        }
    }

    async fn abrir(&self, com: &str, de_mim: bool) -> Result<CanaisAudio, String> {
        let (microfone_tx, microfone) = async_channel::bounded(2);
        let (alto_falante, alto_falante_rx) = async_channel::bounded(PEDACOS_NO_ALTO_FALANTE);
        let chamada = NaPonte {
            id: None,
            com: com.to_owned(),
            de_mim,
            motivo: if de_mim {
                travar(&self.nucleo.motivo).take()
            } else {
                None
            },
            do_agente: Arc::new(Mutex::new(Enquadrador::novo(
                AMOSTRAS_POR_QUADRO,
                QUADROS_DO_AGENTE,
            ))),
            anunciada: Arc::new(AtomicBool::new(false)),
            pelo_agente: false,
            parar: Arc::new(Notify::new()),
        };
        let bomba = Bomba {
            microfone: microfone_tx,
            alto_falante: alto_falante_rx,
            do_agente: Arc::clone(&chamada.do_agente),
            anunciada: Arc::clone(&chamada.anunciada),
            parar: Arc::clone(&chamada.parar),
            audio: {
                let mut conexao = self.travar();
                let Some(conexao) = conexao.as_mut() else {
                    return Err(DESCONECTADO.to_owned());
                };
                if let Some(antiga) = conexao.chamada.replace(chamada) {
                    antiga.parar.notify_one();
                }
                conexao.audio.clone()
            },
        };
        tokio::spawn(bomba.rodar());
        Ok(CanaisAudio {
            microfone,
            alto_falante,
        })
    }

    fn iniciada(&self, estado: &EstadoChamada) -> bool {
        let mut conexao = self.travar();
        // O áudio abriu com o agente conectado; sem ele agora (caiu ou é outra conexão), a
        // chamada ficaria sem quem fale.
        let Some(conexao) = conexao.as_mut() else {
            return false;
        };
        let Some(chamada) = conexao.chamada.as_mut().filter(|ch| ch.id.is_none()) else {
            return false;
        };
        chamada.id = Some(estado.id.clone());
        // A recebida já foi atendida; a feita espera o dono atender.
        if !chamada.de_mim {
            Self::anunciar(&conexao.controle, chamada);
        }
        true
    }

    fn conectada(&self, estado: &EstadoChamada) {
        let conexao = self.travar();
        let Some(conexao) = conexao.as_ref() else {
            return;
        };
        if let Some(chamada) = conexao
            .chamada
            .as_ref()
            .filter(|ch| ch.id.as_deref() == Some(estado.id.as_str()))
        {
            Self::anunciar(&conexao.controle, chamada);
        }
    }

    fn encerrada(&self, id: &str, _situacao: SituacaoChamada, motivo: MotivoFim) {
        let mut conexao = self.travar();
        let Some(conexao) = conexao.as_mut() else {
            return;
        };
        if !conexao
            .chamada
            .as_ref()
            .is_some_and(|ch| ch.id.as_deref() == Some(id))
        {
            return;
        }
        let Some(chamada) = conexao.chamada.take() else {
            return;
        };
        chamada.parar.notify_one();
        if !chamada.anunciada.load(Ordering::Relaxed) {
            return;
        }
        let motivo = if chamada.pelo_agente {
            "agente"
        } else if motivo == MotivoFim::Queda {
            "queda"
        } else {
            "desligou"
        };
        if let Ok(texto) = serde_json::to_string(&ParaAgente::Fim { id, motivo }) {
            let _ = conexao.controle.send(Message::Text(texto.into()));
        }
    }
}

/// Leva o áudio de uma chamada entre o motor e o agente.
struct Bomba {
    /// Para o motor: um quadro a cada [`TIQUE`].
    microfone: async_channel::Sender<Vec<i16>>,
    /// Do motor: pedaços de 320 amostras.
    alto_falante: async_channel::Receiver<Vec<i16>>,
    do_agente: Arc<Mutex<Enquadrador>>,
    anunciada: Arc<AtomicBool>,
    parar: Arc<Notify>,
    audio: mpsc::Sender<Message>,
}

impl Bomba {
    /// Até a chamada acabar ou o motor soltar os canais.
    async fn rodar(self) {
        let mut tique = tokio::time::interval_at(Instant::now() + TIQUE, TIQUE);
        tique.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut para_agente = Enquadrador::novo(AMOSTRAS_POR_QUADRO, QUADROS_DO_AGENTE);
        loop {
            tokio::select! {
                () = self.parar.notified() => break,
                _ = tique.tick() => {
                    let quadro = travar(&self.do_agente)
                        .proximo()
                        .unwrap_or_else(|| vec![0; AMOSTRAS_POR_QUADRO]);
                    if self.microfone.force_send(quadro).is_err() {
                        break;
                    }
                }
                pedaco = self.alto_falante.recv() => {
                    let Ok(pedaco) = pedaco else {
                        break;
                    };
                    if !self.anunciada.load(Ordering::Relaxed) {
                        continue;
                    }
                    para_agente.empurrar(&pedaco);
                    while let Some(quadro) = para_agente.proximo() {
                        let bytes: Vec<u8> = quadro.iter().flat_map(|a| a.to_le_bytes()).collect();
                        // Agente lento: o quadro se perde, a chamada não atrasa.
                        let _ = self.audio.try_send(Message::Binary(bytes.into()));
                    }
                }
            }
        }
    }
}

/// O WebSocket `GET /agente/chamada` sobre as `ligacoes`.
pub(crate) fn rota_chamada(ligacoes: Ligacoes) -> MethodRouter {
    get(conectar).with_state(ligacoes)
}

async fn conectar(State(ligacoes): State<Ligacoes>, ws: WebSocketUpgrade) -> Response {
    let Some((numero, controle, audio)) = ligacoes.ponte.reservar() else {
        return falhar(StatusCode::CONFLICT, "outro agente já está conectado");
    };
    let ponte = ligacoes.ponte.clone();
    ws.on_failed_upgrade(move |_| {
        ponte.soltar(numero);
    })
    .on_upgrade(move |socket| sessao(ligacoes, numero, controle, audio, socket))
}

/// Uma conexão do agente, até ela fechar.
async fn sessao(
    ligacoes: Ligacoes,
    numero: u64,
    mut controle: mpsc::UnboundedReceiver<Message>,
    mut audio: mpsc::Receiver<Message>,
    mut socket: WebSocket,
) {
    loop {
        let enviar = tokio::select! {
            biased;
            texto = controle.recv() => texto,
            recebido = socket.recv() => {
                match recebido {
                    Some(Ok(Message::Binary(dados))) => ligacoes.ponte.recebeu_audio(numero, &dados),
                    Some(Ok(Message::Text(texto))) => {
                        ligacoes.recebeu_texto(numero, texto.as_str()).await;
                    }
                    Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                }
                continue;
            }
            quadro = audio.recv() => quadro,
        };
        match enviar {
            Some(mensagem) => {
                let fechar = matches!(mensagem, Message::Close(_));
                if socket.send(mensagem).await.is_err() || fechar {
                    break;
                }
            }
            None => break,
        }
    }
    if let Some(chamada) = ligacoes.ponte.soltar(numero) {
        // Sem o agente, a chamada não tem quem fale: desliga, e o registro fica com a duração.
        log::warn!(
            "o agente caiu durante a chamada {}",
            chamada.id.as_deref().unwrap_or("?")
        );
        if let Err(erro) = ligacoes.chamadas.desligar().await {
            log::warn!("erro ao desligar a chamada do agente que caiu: {erro}");
        }
    }
}

impl Ligacoes {
    /// Texto do agente: só o `desligar` da chamada que passa pela ponte.
    async fn recebeu_texto(&self, numero: u64, texto: &str) {
        match serde_json::from_str::<DoAgente>(texto) {
            Ok(DoAgente::Desligar { id }) => {
                if self.ponte.pediu_desligar(numero, &id)
                    && let Err(erro) = self.chamadas.desligar().await
                {
                    log::warn!("erro ao desligar a chamada {id} a pedido do agente: {erro}");
                }
            }
            Err(erro) => log::debug!("ponte de áudio: texto do agente ignorado: {erro}"),
        }
    }
}

/// `POST /agente/ligar {motivo}`: liga para o dono e responde no atendimento, na recusa ou no prazo.
pub(super) async fn ligar(agente: Arc<Agente>, pedido: Pedido) -> Saida {
    let corpo: CorpoLigar = ler(pedido).await?;
    let Some(ligacoes) = agente.ligacoes.as_ref() else {
        return Err(falhar(StatusCode::SERVICE_UNAVAILABLE, DESCONECTADO));
    };
    let politica = agente.politica().await?;
    let ligacao = ligacoes
        .ponte
        .ligar(&ligacoes.chamadas, politica.dono(), corpo.motivo)
        .await
        .map_err(|erro| match erro {
            ErroChamada::Ocupado => falhar(StatusCode::CONFLICT, "ocupado"),
            ErroChamada::SemAudio(_) | ErroChamada::Encerrando => {
                falhar(StatusCode::SERVICE_UNAVAILABLE, DESCONECTADO)
            }
            ErroChamada::Invalido(motivo) => falhar(StatusCode::BAD_REQUEST, motivo),
            outro => falhar(StatusCode::BAD_GATEWAY, outro.to_string()),
        })?;
    let resultado = ligacao
        .resultado
        .await
        .map_err(|_| falhar(StatusCode::SERVICE_UNAVAILABLE, "o serviço está encerrando"))?;
    Ok(responder(
        StatusCode::OK,
        &RespostaLigar {
            resultado: match resultado {
                ResultadoLigacao::Atendida => "atendida",
                ResultadoLigacao::NaoAtendida => "nao_atendida",
                ResultadoLigacao::Recusada => "recusada",
            },
            id: ligacao.id,
        },
    ))
}

/// `POST /agente/chamadas/transcricao {id, itens}`: substitui a transcrição da chamada `id`.
pub(super) async fn transcricao(agente: Arc<Agente>, pedido: Pedido) -> Saida {
    let corpo: CorpoTranscricao = ler(pedido).await?;
    let id = corpo.id.clone();
    let banco = agente.servico.banco();
    let conversa = banco
        .usar(move |h| h.gravar_transcricao(&corpo.id, &corpo.itens))
        .await
        .map_err(|erro| match erro {
            ErroServico::Historico(ErroHistorico::NaoEncontrado) => {
                falhar(StatusCode::NOT_FOUND, "chamada desconhecida")
            }
            outro => falhar(StatusCode::SERVICE_UNAVAILABLE, outro.to_string()),
        })?;
    // A janela aberta na conversa troca a linha pela que tem a transcrição.
    match banco.ler(move |h| h.mensagem_por_id(&conversa, &id)).await {
        Ok(mensagem) => agente
            .servico
            .publicar(Evento::Mensagem(Box::new(mensagem))),
        Err(erro) => log::warn!("erro ao ler a linha da chamada com a transcrição: {erro}"),
    }
    Ok(ok())
}

fn travar<T>(trava: &Mutex<T>) -> MutexGuard<'_, T> {
    trava.lock().unwrap_or_else(PoisonError::into_inner)
}
