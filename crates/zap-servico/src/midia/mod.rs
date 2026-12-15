//! Mídia das mensagens: download sob demanda pelo motor, cache em disco com teto e reenvio da
//! mídia vencida.
//!
//! # Cache
//!
//! Os arquivos ficam na pasta `midia/` da conta, com o nome igual ao SHA-256 do arquivo cifrado
//! em hexadecimal (64 caracteres, o [`zap_regras::midia::parte_baixavel`]): a mesma mídia
//! encaminhada em várias conversas vira um arquivo só, e o conteúdo de um nome nunca muda. A
//! pasta é 0700 e os arquivos, 0600. O download escreve em `.baixando-<nome>` e renomeia no fim:
//! nunca fica arquivo pela metade com o nome final.
//!
//! O teto é de 2 GB ([`LIMITE_CACHE`]). Depois de cada download e de cada [`Midias::guardar`], a
//! limpeza apaga os arquivos menos usados até o cache caber no teto (LRU). O uso é a data de
//! modificação, que cada leitura renova pelo relógio do serviço. A limpeza não toca no arquivo
//! recém-gravado nem nos usados no último minuto.
//!
//! # Concorrência
//!
//! - Duas buscas da mesma mídia ao mesmo tempo baixam uma vez só: a primeira registra o download
//!   pelo nome do arquivo, e as outras esperam o resultado dela.
//!   Quem pede o reenvio e recebe "indisponível" de um download que não o pedia tenta de novo,
//!   pedindo.
//! - A busca devolve o arquivo já aberto ([`ArquivoMidia::arquivo`]). Apagar o nome de um arquivo
//!   aberto não afeta quem o lê, então a limpeza não corta uma leitura em curso. Se a limpeza
//!   apagar o arquivo entre o fim do download e a abertura, a busca baixa de novo, até
//!   [`TENTATIVAS`] vezes.
//! - Em [`Midias::obter`], o download segue numa tarefa própria mesmo que quem pediu desista,
//!   porque outra busca pode estar esperando por ele; um pânico no download vira
//!   [`ErroMidia::Interrompido`] para todos que esperam. Em [`Midias::obter_com_prazo`], desistir
//!   (soltar o futuro, como faz o `tokio::time::timeout`) cancela o download; quem esperava por
//!   ele passa a baixar por conta própria, sem gastar tentativa.
//! - Cada download e cada gravação escrevem num temporário próprio, apagado quando falham ou são
//!   cancelados. Os que sobram de um processo morto saem na limpeza depois de uma hora parados.

mod baixar;
mod cache;
mod previa;

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use thiserror::Error;
use tokio::sync::watch;
use waproto::protobuf::Message as _;
use waproto::whatsapp as wa;

use zap_motor_contrato::ErroMotor;
use zap_regras::midia::{TipoBaixavel, descrever, miniatura, parte_baixavel};

use crate::arquivo;
use crate::erro::ErroServico;
use crate::servico::Servico;

use previa::Previas;
pub use previa::{QuadroDeVideo, QuadroPeloFfmpeg};

/// Tamanho máximo do cache de mídia: 2 GB.
pub const LIMITE_CACHE: u64 = 2 << 30;

/// Quantos downloads terminados uma busca aceita ver sumir do cache antes de abrir o arquivo.
const TENTATIVAS: usize = 3;

/// Falha de uma busca de mídia. A 5.4 traduz para HTTP: [`ErroMidia::SemMidia`] é 404,
/// [`ErroMidia::Indisponivel`] é 410 e o resto, 502.
///
/// É `Clone` porque as buscas que esperam o mesmo download recebem o mesmo erro.
#[derive(Debug, Clone, Error)]
#[non_exhaustive]
pub enum ErroMidia {
    /// A mensagem não tem mídia baixável, não existe ou é antiga, sem o original guardado.
    /// Também é o nome inválido em [`Midias::guardar`].
    #[error("mensagem sem mídia")]
    SemMidia,
    /// O servidor não tem mais o arquivo e o celular não o reenviou, ou o reenvio não foi pedido.
    #[error("mídia indisponível")]
    Indisponivel,
    /// O motor falhou no download ou no pedido de reenvio.
    #[error(transparent)]
    Motor(#[from] ErroMotor),
    /// O histórico falhou ao ler a mensagem.
    #[error(transparent)]
    Servico(Arc<ErroServico>),
    /// A pasta ou um arquivo do cache falhou.
    #[error("cache de mídia: {0}")]
    Disco(Arc<io::Error>),
    /// O download parou no meio com um pânico; o próximo pedido baixa de novo.
    #[error("o download da mídia foi interrompido")]
    Interrompido,
}

/// A mídia pronta para servir.
#[derive(Debug)]
pub struct ArquivoMidia {
    /// O arquivo decifrado, já aberto para leitura.
    pub arquivo: File,
    /// O caminho no cache.
    pub caminho: PathBuf,
    /// O tipo MIME declarado por quem mandou (`application/octet-stream` quando falta). Vem de
    /// fora: quem serve decide o que pode ser exibido.
    pub mime: String,
    /// O nome original do arquivo (documentos); vazio nos outros tipos.
    pub nome: String,
}

/// O download e o cache de mídia de uma conta. Clonar é barato e compartilha o mesmo estado.
#[derive(Clone)]
pub struct Midias {
    interno: Arc<Interno>,
    previas: Arc<Previas>,
}

struct Interno {
    servico: Servico,
    pasta: PathBuf,
    limite: u64,
    /// Os downloads em andamento, pelo nome do arquivo.
    em_andamento: Mutex<HashMap<String, Andamento>>,
    /// Quantas buscas esperam o download de outra.
    esperando: AtomicUsize,
    /// Uma limpeza do cache por vez.
    limpeza: Arc<Mutex<()>>,
}

/// O resultado de um download em andamento: `None` enquanto ele corre.
type Espera = watch::Receiver<Option<Result<(), ErroMidia>>>;

/// Um download em andamento.
#[derive(Clone)]
struct Andamento {
    espera: Espera,
    /// Se ele pede o reenvio ao celular quando a mídia venceu.
    reenvia: bool,
}

/// O que se sabe da mensagem para baixar a mídia dela.
#[derive(Clone)]
struct Pedido {
    conversa: String,
    id: String,
    mensagem: wa::Message,
    tipo: TipoBaixavel,
    /// O nome do arquivo em cache (o hash).
    nome: String,
    mime: String,
    nome_arquivo: String,
    reenviar: bool,
}

/// Quem paga o download.
#[derive(Clone, Copy)]
enum Modo {
    /// Numa tarefa própria: segue mesmo que quem pediu desista.
    Desacoplado,
    /// No futuro de quem pediu: desistir cancela o download.
    Vinculado,
}

/// A vez de uma busca diante dos downloads em andamento.
enum Vez {
    /// Outra busca já baixa o arquivo.
    Esperar(Andamento),
    /// Esta busca baixa e avisa as outras pelo registro.
    Baixar(Registro),
}

/// Como terminou o download que uma busca fez ou esperou.
enum Fim {
    /// Terminou com o `resultado`; `reenviou` diz se ele pedia o reenvio.
    Terminou {
        resultado: Result<(), ErroMidia>,
        reenviou: bool,
    },
    /// Quem baixava desistiu antes de terminar.
    Cancelado,
}

/// Conta uma busca na espera enquanto vive.
struct NaEspera<'a>(&'a AtomicUsize);

/// O download registrado em andamento. Concluir avisa quem espera; soltar sem concluir (busca
/// cancelada) só tira o registro, e quem espera tenta de novo.
struct Registro {
    interno: Arc<Interno>,
    nome: String,
    aviso: watch::Sender<Option<Result<(), ErroMidia>>>,
}

impl Midias {
    /// O cache na `pasta` (a `midia/` da pasta de dados da conta), com o teto de
    /// [`LIMITE_CACHE`].
    pub fn nova(servico: Servico, pasta: PathBuf) -> Self {
        Self::com_limite(servico, pasta, LIMITE_CACHE)
    }

    /// Como [`Midias::nova`], com outro teto em bytes.
    pub fn com_limite(servico: Servico, pasta: PathBuf, limite: u64) -> Self {
        Self {
            interno: Arc::new(Interno {
                servico,
                pasta,
                limite,
                em_andamento: Mutex::new(HashMap::new()),
                esperando: AtomicUsize::new(0),
                limpeza: Arc::new(Mutex::new(())),
            }),
            previas: Arc::new(Previas::com(Arc::new(QuadroPeloFfmpeg))),
        }
    }

    /// Troca quem tira o quadro da prévia do vídeo ([`QuadroPeloFfmpeg`] por padrão).
    #[must_use]
    pub fn com_quadro(self, quadro: Arc<dyn QuadroDeVideo>) -> Self {
        Self {
            previas: Arc::new(Previas::com(quadro)),
            ..self
        }
    }

    /// A mídia da mensagem, do cache ou baixada agora. O download segue mesmo que quem pediu
    /// desista. Para `GET /api/conversas/{jid}/mensagens/{id}/midia` (`?reenviar=1` é
    /// `reenviar`).
    ///
    /// Sem `reenviar`, a mídia vencida no servidor volta como indisponível na hora: pedir de novo
    /// ao celular só quando o usuário pede, como no WhatsApp Web. Com `reenviar`, pede o reenvio
    /// ao celular, espera e baixa de novo.
    ///
    /// # Errors
    ///
    /// [`ErroMidia::SemMidia`] quando a mensagem não tem mídia baixável;
    /// [`ErroMidia::Indisponivel`] com a mídia vencida sem reenvio, ou quando o celular não a
    /// tem mais ou não responde; [`ErroMidia::Motor`], [`ErroMidia::Servico`] e
    /// [`ErroMidia::Disco`] nas outras falhas.
    pub async fn obter(
        &self,
        conversa: &str,
        id: &str,
        reenviar: bool,
    ) -> Result<ArquivoMidia, ErroMidia> {
        self.buscar(conversa, id, reenviar, Modo::Desacoplado).await
    }

    /// Como [`Midias::obter`] sem reenvio, com o download preso a quem pediu: soltar o futuro
    /// (o prazo do pedido) cancela o download. Para `GET /agente/midia`.
    ///
    /// # Errors
    ///
    /// Os de [`Midias::obter`].
    pub async fn obter_com_prazo(
        &self,
        conversa: &str,
        id: &str,
    ) -> Result<ArquivoMidia, ErroMidia> {
        self.buscar(conversa, id, false, Modo::Vinculado).await
    }

    /// O JPEG pequeno guardado na própria mensagem (o PNG, na figurinha); vazio quando não há ou
    /// quando a leitura falha. Para `GET /api/conversas/{jid}/mensagens/{id}/miniatura`.
    pub async fn miniatura(&self, conversa: &str, id: &str) -> Vec<u8> {
        let (c, i) = (conversa.to_owned(), id.to_owned());
        match self
            .interno
            .servico
            .banco()
            .ler(move |h| h.bruto_de(&c, &i))
            .await
        {
            Ok(Some(bruto)) => miniatura(&bruto),
            Ok(None) | Err(_) => Vec::new(),
        }
    }

    /// Coloca no cache um arquivo que a conta acabou de enviar, com o nome pelo hash do arquivo
    /// cifrado. Chamado pelo envio de mídia.
    ///
    /// # Errors
    ///
    /// [`ErroMidia::SemMidia`] quando o nome não é um hash válido; [`ErroMidia::Disco`] quando a
    /// gravação falha.
    pub async fn guardar(&self, nome: &str, dados: Vec<u8>) -> Result<(), ErroMidia> {
        if !cache::nome_valido(nome) {
            return Err(ErroMidia::SemMidia);
        }
        let caminho = self.interno.pasta.join(nome);
        let agora = self.interno.agora();
        let destino = caminho.clone();
        cache::bloqueio(move || arquivo::gravar(&destino, cache::GUARDANDO, &dados, Some(agora)))
            .await?;
        self.interno.limpar(caminho).await;
        Ok(())
    }

    /// Apaga o cache inteiro; a mídia é baixada de novo quando alguém a abrir. Os temporários
    /// dos downloads em andamento (nome com ponto) ficam. Falhas são ignoradas. Para
    /// `POST /api/armazenamento/limpar-midia`.
    pub async fn limpar_cache(&self) {
        let pasta = self.interno.pasta.clone();
        if let Err(erro) = cache::bloqueio(move || {
            cache::limpar_tudo(&pasta);
            Ok(())
        })
        .await
        {
            log::warn!("erro ao limpar o cache de mídia: {erro}");
        }
    }

    /// Quantas buscas esperam agora um download que outra busca faz. Só para os testes
    /// conferirem a espera.
    #[doc(hidden)]
    pub fn buscas_esperando(&self) -> usize {
        self.interno.esperando.load(Ordering::SeqCst)
    }

    async fn buscar(
        &self,
        conversa: &str,
        id: &str,
        reenviar: bool,
        modo: Modo,
    ) -> Result<ArquivoMidia, ErroMidia> {
        let pedido = self.interno.pedido(conversa, id, reenviar).await?;
        let caminho = self.interno.pasta.join(&pedido.nome);
        let mut terminados = 0;
        loop {
            let agora = self.interno.agora();
            let aberto = caminho.clone();
            if let Some(arquivo) = cache::bloqueio(move || cache::abrir(&aberto, agora)).await? {
                return Ok(ArquivoMidia {
                    arquivo,
                    caminho,
                    mime: pedido.mime,
                    nome: pedido.nome_arquivo,
                });
            }
            if terminados == TENTATIVAS {
                return Err(ErroMidia::Disco(Arc::new(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!(
                        "a mídia {} sumiu do cache depois de {TENTATIVAS} downloads",
                        pedido.nome
                    ),
                ))));
            }
            match self.baixar_ou_esperar(&pedido, modo).await {
                // Quem baixava desistiu: esta busca tenta de novo, sem gastar tentativa.
                Fim::Cancelado => {}
                // O download terminou, mas o arquivo pode sumir antes da abertura.
                Fim::Terminou {
                    resultado: Ok(()), ..
                } => terminados += 1,
                // Quem baixava não pediu o reenvio que esta busca pede: tenta de novo, pedindo.
                Fim::Terminou {
                    resultado: Err(ErroMidia::Indisponivel),
                    reenviou: false,
                } if pedido.reenviar => {}
                Fim::Terminou {
                    resultado: Err(erro),
                    ..
                } => return Err(erro),
            }
        }
    }

    /// Baixa a mídia, ou espera o download que outra busca já faz.
    async fn baixar_ou_esperar(&self, pedido: &Pedido, modo: Modo) -> Fim {
        let registro = match Interno::vez(&self.interno, pedido) {
            Vez::Esperar(andamento) => {
                let _na_espera = NaEspera::nova(&self.interno.esperando);
                return esperar(andamento.espera, andamento.reenvia).await;
            }
            Vez::Baixar(registro) => registro,
        };
        match modo {
            Modo::Vinculado => {
                let resultado = self.interno.baixar(pedido.clone()).await;
                registro.concluir(resultado.clone());
                Fim::Terminou {
                    resultado,
                    reenviou: pedido.reenviar,
                }
            }
            Modo::Desacoplado => {
                let espera = registro.aviso.subscribe();
                let interno = Arc::clone(&self.interno);
                let download = pedido.clone();
                tokio::spawn(async move {
                    // Numa tarefa à parte, o pânico do download vira falha dele, entregue a quem
                    // espera; sem isso, cada busca que esperava tentaria de novo.
                    match tokio::spawn(async move { interno.baixar(download).await }).await {
                        Ok(resultado) => registro.concluir(resultado),
                        Err(erro) if erro.is_panic() => {
                            log::error!("o download da mídia {} parou com pânico", registro.nome);
                            registro.concluir(Err(ErroMidia::Interrompido));
                        }
                        // Cancelado com o serviço encerrando: soltar o registro avisa quem espera.
                        Err(_) => {}
                    }
                });
                esperar(espera, pedido.reenviar).await
            }
        }
    }
}

impl Interno {
    /// Lê a mensagem e descobre a parte que se baixa e o nome do arquivo em cache.
    async fn pedido(&self, conversa: &str, id: &str, reenviar: bool) -> Result<Pedido, ErroMidia> {
        let (c, i) = (conversa.to_owned(), id.to_owned());
        let bruto = self
            .servico
            .banco()
            .ler(move |h| h.bruto_de(&c, &i))
            .await
            .map_err(|erro| ErroMidia::Servico(Arc::new(erro)))?
            .ok_or(ErroMidia::SemMidia)?;
        let info = descrever(&bruto).ok_or(ErroMidia::SemMidia)?;
        let mensagem = wa::Message::decode_from_slice(&bruto).map_err(|_| ErroMidia::SemMidia)?;
        let (tipo, nome) = parte_baixavel(&mensagem)
            .filter(|(tipo, _)| info.baixavel || *tipo == TipoBaixavel::ImagemLink)
            .filter(|(_, nome)| cache::nome_valido(nome))
            .ok_or(ErroMidia::SemMidia)?;
        let mime = if tipo == TipoBaixavel::ImagemLink {
            "image/jpeg".to_owned()
        } else if info.mime.is_empty() {
            "application/octet-stream".to_owned()
        } else {
            info.mime
        };
        Ok(Pedido {
            conversa: conversa.to_owned(),
            id: id.to_owned(),
            mensagem,
            tipo,
            nome,
            mime,
            nome_arquivo: info.nome_arquivo,
            reenviar,
        })
    }

    /// Registra o download do pedido, ou devolve o que já está em andamento.
    fn vez(interno: &Arc<Self>, pedido: &Pedido) -> Vez {
        let mut em_andamento = interno.travar_andamento();
        if let Some(andamento) = em_andamento.get(&pedido.nome) {
            return Vez::Esperar(andamento.clone());
        }
        let (aviso, espera) = watch::channel(None);
        em_andamento.insert(
            pedido.nome.clone(),
            Andamento {
                espera,
                reenvia: pedido.reenviar,
            },
        );
        Vez::Baixar(Registro {
            interno: Arc::clone(interno),
            nome: pedido.nome.clone(),
            aviso,
        })
    }

    /// Apaga os menos usados até o cache caber no teto, sem tocar em `manter`.
    async fn limpar(&self, manter: PathBuf) {
        let pasta = self.pasta.clone();
        let limite = self.limite;
        let agora = self.agora();
        let limpeza = Arc::clone(&self.limpeza);
        let em_andamento: HashSet<String> = self.travar_andamento().keys().cloned().collect();
        let resultado = cache::bloqueio(move || {
            // A trava só ordena as limpezas: um pânico no meio não deixa estado pela metade.
            let _uma_por_vez = limpeza.lock().unwrap_or_else(PoisonError::into_inner);
            cache::limpar(&pasta, limite, &manter, agora, &em_andamento);
            Ok(())
        })
        .await;
        if let Err(erro) = resultado {
            log::warn!("erro ao limpar o cache de mídia: {erro}");
        }
    }

    /// O instante do relógio do serviço, para a data de uso dos arquivos.
    fn agora(&self) -> SystemTime {
        arquivo::instante(self.servico.relogio().agora())
    }

    fn travar_andamento(&self) -> std::sync::MutexGuard<'_, HashMap<String, Andamento>> {
        // O mapa só guarda as esperas: um pânico no meio não deixa estado pela metade.
        self.em_andamento
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl Registro {
    /// Tira o registro e entrega o resultado a quem espera.
    fn concluir(self, resultado: Result<(), ErroMidia>) {
        self.tirar();
        self.aviso.send_replace(Some(resultado));
    }

    /// Tira o registro do mapa, se ainda for este.
    fn tirar(&self) {
        let mut em_andamento = self.interno.travar_andamento();
        if em_andamento
            .get(&self.nome)
            .is_some_and(|andamento| andamento.espera.same_channel(&self.aviso.subscribe()))
        {
            em_andamento.remove(&self.nome);
        }
    }
}

impl Drop for Registro {
    fn drop(&mut self) {
        self.tirar();
    }
}

impl<'a> NaEspera<'a> {
    fn nova(esperando: &'a AtomicUsize) -> Self {
        esperando.fetch_add(1, Ordering::SeqCst);
        Self(esperando)
    }
}

impl Drop for NaEspera<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Espera o download em andamento, que pede o reenvio se `reenviou`.
async fn esperar(mut espera: Espera, reenviou: bool) -> Fim {
    match espera.wait_for(Option::is_some).await {
        Ok(resultado) => resultado
            .clone()
            .map_or(Fim::Cancelado, |resultado| Fim::Terminou {
                resultado,
                reenviou,
            }),
        Err(_) => Fim::Cancelado,
    }
}
