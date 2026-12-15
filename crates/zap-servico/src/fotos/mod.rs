//! Fotos de perfil das conversas e da conta: cache em disco com validade, fila de uma busca por
//! segundo, troca e remoção da foto do grupo e troca da foto da conta.
//!
//! # Cache
//!
//! Cada foto fica em `fotos/<id>.jpg` na pasta da conta, com o ID que o WhatsApp dá à foto; o
//! histórico guarda, por conversa, o ID e quando ele foi consultado (`foto_id` e
//! `foto_buscada_em`). A foto vale por sete dias ([`VALIDADE_FOTO`]); depois, a consulta leva o
//! ID atual, e o WhatsApp só manda a foto se ela mudou. "Sem foto" também fica guardado pela
//! mesma validade. Pasta 0700 e arquivos 0600.
//!
//! # Fila
//!
//! As consultas ao WhatsApp saem no máximo uma por segundo, para não disparar rajadas de pedidos
//! que chamem a atenção do WhatsApp. A vez se toma só na hora de sair, pelo relógio do tokio (nos
//! testes, pausado): quem espera dorme até a próxima vez livre e confere de novo, e quem desiste
//! na fila não consulta nem deixa vez reservada para trás. Duas buscas da mesma conversa não
//! consultam juntas: a segunda espera a primeira e usa o que ela guardou.

mod http;
mod preparo;

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use thiserror::Error;
use tokio::time::Instant;
use wacore_binary::{Jid, Server};

use zap_motor_contrato::{AlvoFoto, ConsultaFoto, ErroMotor, InfoFoto, TamanhoFoto};

use crate::acoes::ESPERA_RECONEXAO;
use crate::arquivo;
use crate::erro::ErroServico;
use crate::servico::Servico;
use crate::tarefa;

pub use http::{BaixadorFoto, BaixadorHttp, ErroBaixarFoto};
pub use preparo::{ErroPreparo, FotoQuadrada, PreparadorFoto};

pub(crate) use preparo::{gravar_entrada, rodar};

/// Quanto a foto em cache vale antes de perguntar de novo ao WhatsApp, em segundos: sete dias.
pub const VALIDADE_FOTO: i64 = 7 * 24 * 3600;

/// Maior imagem aceita para a foto do grupo ou da conta: 20 MB.
/// A 5.4 limita o corpo do pedido com ele; a foto vai reduzida a 640x640.
pub const LIMITE_FOTO: usize = 20 << 20;

/// Maior foto baixada do CDN.
const LIMITE_DOWNLOAD: u64 = 5 << 20;

/// Intervalo mínimo entre duas consultas ao WhatsApp.
const INTERVALO: Duration = Duration::from_secs(1);

/// Prazo da busca em segundo plano.
const PRAZO_SEGUNDO_PLANO: Duration = Duration::from_secs(600);

/// Prefixo do temporário da gravação de uma foto.
const GRAVANDO: &str = "gravando";

/// Falha de uma operação de foto. A 5.4 traduz para HTTP: no `GET` da foto, [`ErroFoto::SemFoto`]
/// é 404 guardável por uma hora, [`ErroFoto::Pendente`] é 404 sem cache e o resto, 502; na troca e
/// na remoção, [`ErroFoto::PerfilInvalido`] é 400, [`ErroFoto::ImagemGrande`] é 413 e o resto, 502.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ErroFoto {
    /// A conversa não tem foto, ou a privacidade dela a esconde.
    #[error("sem foto de perfil")]
    SemFoto,
    /// A foto está sendo buscada; um evento `conversa` avisa quando chegar.
    #[error("foto sendo buscada")]
    Pendente,
    /// O JID da conversa não é válido.
    #[error("JID inválido {0:?}")]
    JidInvalido(String),
    /// A foto de grupo foi pedida para uma conversa que não é grupo.
    #[error("não é um grupo")]
    NaoEGrupo,
    /// A imagem passa de [`LIMITE_FOTO`].
    #[error("imagem grande demais (máximo de 20 MB)")]
    ImagemGrande,
    /// A foto da conta veio vazia ou não pôde ser lida.
    #[error("perfil inválido: {0}")]
    PerfilInvalido(String),
    /// O WhatsApp devolveu um ID de foto que não serve de nome de arquivo.
    #[error("id de foto inesperado {0:?}")]
    IdInesperado(String),
    /// A foto do grupo não pôde ser preparada.
    #[error("preparando a foto: {0}")]
    Preparo(#[source] ErroPreparo),
    /// O download da foto pelo CDN falhou.
    #[error("baixando foto: {0}")]
    Download(#[from] ErroBaixarFoto),
    /// O motor falhou na consulta, na troca ou na remoção.
    #[error(transparent)]
    Motor(#[from] ErroMotor),
    /// O histórico falhou ao ler ou gravar a foto da conversa.
    #[error(transparent)]
    Servico(#[from] ErroServico),
    /// A pasta ou um arquivo das fotos falhou.
    #[error("pasta das fotos: {0}")]
    Disco(#[from] io::Error),
}

/// As fotos de perfil de uma conta. Clonar é barato e compartilha o mesmo estado.
#[derive(Clone)]
pub struct Fotos {
    interno: Arc<Interno>,
}

struct Interno {
    servico: Servico,
    pasta: PathBuf,
    baixador: Arc<dyn BaixadorFoto>,
    preparador: Arc<dyn PreparadorFoto>,
    /// A próxima vez livre na fila das consultas.
    proxima_vez: Mutex<Option<Instant>>,
    /// As conversas com busca em segundo plano em andamento.
    buscando: Mutex<HashSet<String>>,
    /// A vez de consultar de cada conversa com consulta em andamento.
    consultas: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

/// O que o cache responde sem perguntar ao WhatsApp.
enum Cache {
    /// A foto guardada, dentro da validade.
    Valida(PathBuf),
    /// "Sem foto", dentro da validade.
    SemFoto,
    /// Nada válido guardado: só o WhatsApp responde. Leva o ID guardado e o arquivo dele, quando
    /// ainda está no disco (a foto vencida).
    Fora {
        id: String,
        guardada: Option<PathBuf>,
    },
}

/// A vez de consultar uma conversa; soltar passa a vez a quem espera, e o último tira a conversa
/// do mapa.
struct VezDaConversa<'a> {
    interno: &'a Interno,
    jid: String,
    /// Solta a trava da conversa por último, depois do `Drop`.
    _vez: tokio::sync::OwnedMutexGuard<()>,
}

/// Tira a conversa das buscas em andamento ao terminar, também com pânico ou cancelamento.
struct FimDaBusca {
    interno: Arc<Interno>,
    jid: String,
}

impl Fotos {
    /// As fotos na `pasta` (a `fotos/` da pasta de dados da conta), baixadas pela rede
    /// ([`BaixadorHttp`]) e preparadas pelo ffmpeg ([`FotoQuadrada`]).
    pub fn nova(servico: Servico, pasta: PathBuf) -> Self {
        Self::com(
            servico,
            pasta,
            Arc::new(BaixadorHttp::default()),
            Arc::new(FotoQuadrada),
        )
    }

    /// Como [`Fotos::nova`], com o download e o preparo dados.
    pub fn com(
        servico: Servico,
        pasta: PathBuf,
        baixador: Arc<dyn BaixadorFoto>,
        preparador: Arc<dyn PreparadorFoto>,
    ) -> Self {
        Self {
            interno: Arc::new(Interno {
                servico,
                pasta,
                baixador,
                preparador,
                proxima_vez: Mutex::new(None),
                buscando: Mutex::new(HashSet::new()),
                consultas: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// Responde na hora, sem esperar a fila: a foto em cache, [`ErroFoto::SemFoto`], ou
    /// [`ErroFoto::Pendente`] enquanto a busca corre em segundo plano (um evento `conversa`
    /// avisa quando terminar). A foto vencida que ainda está no disco continua servida até a
    /// resposta chegar: as buscadas no mesmo dia vencem juntas e, sem isso, sumiriam todas da
    /// lista de uma vez. Para `GET /api/conversas/{jid}/foto`.
    ///
    /// # Errors
    ///
    /// [`ErroFoto::SemFoto`], [`ErroFoto::Pendente`], [`ErroFoto::JidInvalido`] e as falhas do
    /// histórico e do disco.
    pub async fn foto(&self, jid: &str) -> Result<PathBuf, ErroFoto> {
        jid_de(jid)?;
        let antiga = match self.interno.do_cache(jid).await? {
            Cache::Valida(caminho) => return Ok(caminho),
            Cache::SemFoto => return Err(ErroFoto::SemFoto),
            Cache::Fora { guardada, .. } => guardada,
        };
        self.buscar_em_segundo_plano(jid);
        antiga.ok_or(ErroFoto::Pendente)
    }

    /// O arquivo da foto, consultando o WhatsApp só quando o cache venceu; a consulta espera a
    /// vez na fila.
    ///
    /// # Errors
    ///
    /// [`ErroFoto::SemFoto`] quando não há foto ou ela está escondida;
    /// [`ErroFoto::JidInvalido`], [`ErroFoto::IdInesperado`], [`ErroFoto::Download`],
    /// [`ErroFoto::Motor`], [`ErroFoto::Servico`] e [`ErroFoto::Disco`] nas outras falhas.
    pub async fn obter(&self, jid: &str) -> Result<PathBuf, ErroFoto> {
        self.interno.obter(jid).await
    }

    /// Troca a foto do grupo; dados vazios removem. A foto vai como JPEG 640x640 e já entra no
    /// cache, para a interface mostrar a nova sem esperar o WhatsApp. Para
    /// `POST /api/conversas/{jid}/grupo/foto`.
    ///
    /// # Errors
    ///
    /// [`ErroFoto::NaoEGrupo`], [`ErroFoto::ImagemGrande`], [`ErroFoto::Preparo`] e
    /// [`ErroFoto::Motor`] (sem permissão de admin, sem conexão).
    pub async fn definir_foto_grupo(&self, conversa: &str, dados: Vec<u8>) -> Result<(), ErroFoto> {
        let grupo = grupo_de(conversa)?;
        if dados.is_empty() {
            return self.interno.remover_do_grupo(grupo).await;
        }
        if dados.len() > LIMITE_FOTO {
            return Err(ErroFoto::ImagemGrande);
        }
        let jpeg = self
            .interno
            .preparador
            .preparar(dados)
            .await
            .map_err(ErroFoto::Preparo)?;
        let alvo = AlvoFoto::Grupo(grupo.clone());
        let id = self
            .interno
            .servico
            .motor()
            .definir_foto(&alvo, jpeg.clone())
            .await?;
        self.interno
            .depois_da_troca(&grupo.to_string(), id, Some(jpeg))
            .await;
        Ok(())
    }

    /// Remove a foto do grupo, para `POST /api/conversas/{jid}/grupo/foto/remover`.
    ///
    /// # Errors
    ///
    /// [`ErroFoto::NaoEGrupo`] e [`ErroFoto::Motor`] (sem permissão de admin, sem conexão).
    pub async fn remover_foto_grupo(&self, conversa: &str) -> Result<(), ErroFoto> {
        let grupo = grupo_de(conversa)?;
        self.interno.remover_do_grupo(grupo).await
    }

    /// Troca a foto da própria conta. A foto vai como JPEG 640x640, sem alvo no pedido (o que
    /// troca a foto de quem pede), e já entra no cache. Para `POST /api/perfil/foto`.
    ///
    /// # Errors
    ///
    /// [`ErroFoto::PerfilInvalido`] com a imagem vazia ou que não pôde ser lida;
    /// [`ErroFoto::ImagemGrande`]; [`ErroFoto::Motor`] sem conexão depois de esperar um minuto,
    /// sem sessão ou com a troca recusada.
    pub async fn definir_foto_perfil(&self, dados: Vec<u8>) -> Result<(), ErroFoto> {
        if dados.is_empty() {
            return Err(ErroFoto::PerfilInvalido("escolha uma imagem".to_owned()));
        }
        if dados.len() > LIMITE_FOTO {
            return Err(ErroFoto::ImagemGrande);
        }
        let jpeg = self
            .interno
            .preparador
            .preparar(dados)
            .await
            .map_err(|erro| {
                ErroFoto::PerfilInvalido(format!("a imagem não pôde ser lida ({erro})"))
            })?;
        let motor = self.interno.servico.motor();
        if !motor.conectado() && !motor.esperar_conexao(ESPERA_RECONEXAO).await {
            return Err(ErroMotor::Desconectado.into());
        }
        let id = motor.definir_foto(&AlvoFoto::Propria, jpeg.clone()).await?;
        let eu = motor.eu().ok_or(ErroMotor::SemSessao)?;
        self.interno
            .depois_da_troca(&eu.to_string(), id, Some(jpeg))
            .await;
        Ok(())
    }

    /// Quantas consultas esperam agora a de outra busca da mesma conversa. Só para os testes
    /// conferirem a espera.
    #[doc(hidden)]
    pub fn consultas_esperando(&self) -> usize {
        // Cada trava é segura pelo mapa, por quem tem a vez e por quem espera.
        self.interno
            .travar_consultas()
            .values()
            .map(|vez| Arc::strong_count(vez).saturating_sub(2))
            .sum()
    }

    /// Dispara uma busca por conversa, sem repetir a que já está em curso, e avisa a interface
    /// quando ela termina.
    fn buscar_em_segundo_plano(&self, jid: &str) {
        let nova = self.interno.travar_buscando().insert(jid.to_owned());
        if !nova {
            return;
        }
        let fim = FimDaBusca {
            interno: Arc::clone(&self.interno),
            jid: jid.to_owned(),
        };
        tokio::spawn(async move {
            let interno = Arc::clone(&fim.interno);
            match tokio::time::timeout(PRAZO_SEGUNDO_PLANO, interno.obter(&fim.jid)).await {
                Ok(Ok(_) | Err(ErroFoto::SemFoto)) => interno.servico.publicar_conversa(&fim.jid),
                Ok(Err(erro)) => log::warn!("foto de perfil indisponível: {erro}"),
                Err(_) => log::warn!("foto de perfil indisponível: a busca passou de 10 min"),
            }
            drop(fim);
        });
    }
}

impl Interno {
    async fn obter(&self, jid: &str) -> Result<PathBuf, ErroFoto> {
        let alvo = jid_de(jid)?;
        let _vez = self.vez_da_conversa(jid).await;
        let id = match self.do_cache(jid).await? {
            Cache::Valida(caminho) => return Ok(caminho),
            Cache::SemFoto => return Err(ErroFoto::SemFoto),
            // Arquivo sumido: pergunta sem o ID, para o WhatsApp mandar a foto de novo.
            Cache::Fora {
                id,
                guardada: Some(_),
            } => id,
            Cache::Fora { guardada: None, .. } => String::new(),
        };
        self.esperar_vez().await;
        let existente = (!id.is_empty()).then_some(id.as_str());
        let consulta = self
            .servico
            .motor()
            .buscar_foto(&alvo, TamanhoFoto::Completa, existente)
            .await;
        let agora = self.servico.relogio().agora().as_second();
        match consulta {
            Err(ErroMotor::FotoNaoDefinida | ErroMotor::FotoSemPermissao) => {
                self.gravar_id_ou_avisar(jid, "", agora).await;
                Err(ErroFoto::SemFoto)
            }
            Err(erro) => Err(erro.into()),
            Ok(ConsultaFoto::Inalterada) => {
                let caminho = self
                    .caminho(&id)
                    .ok_or_else(|| ErroFoto::IdInesperado(id.clone()))?;
                self.gravar_id_ou_avisar(jid, &id, agora).await;
                Ok(caminho)
            }
            Ok(ConsultaFoto::Encontrada(info)) => self.guardar_nova(jid, &id, info, agora).await,
        }
    }

    /// Baixa a foto nova, guarda no disco, apaga a anterior e grava o ID no histórico.
    async fn guardar_nova(
        &self,
        jid: &str,
        anterior: &str,
        info: InfoFoto,
        agora: i64,
    ) -> Result<PathBuf, ErroFoto> {
        let Some(caminho) = self.caminho(&info.id) else {
            return Err(ErroFoto::IdInesperado(info.id));
        };
        let baixador = Arc::clone(&self.baixador);
        let url = info.url;
        let dados = bloqueio(move || Ok(baixador.baixar(&url, LIMITE_DOWNLOAD))).await??;
        self.gravar_arquivo(&caminho, dados).await?;
        if !anterior.is_empty()
            && anterior != info.id
            && let Some(antigo) = self.caminho(anterior)
        {
            // A anterior só ocupa espaço; se não sair agora, fica até a próxima troca.
            let _ = bloqueio(move || std::fs::remove_file(antigo)).await;
        }
        let (j, i) = (jid.to_owned(), info.id);
        self.servico
            .banco()
            .usar(move |h| h.definir_foto(&j, &i, agora))
            .await?;
        Ok(caminho)
    }

    async fn remover_do_grupo(&self, grupo: Jid) -> Result<(), ErroFoto> {
        self.servico
            .motor()
            .remover_foto(&AlvoFoto::Grupo(grupo.clone()))
            .await?;
        self.depois_da_troca(&grupo.to_string(), String::new(), None)
            .await;
        Ok(())
    }

    /// Depois da troca (com o JPEG enviado) ou da remoção: guarda a foto no cache, grava o ID no
    /// histórico e avisa a interface. A troca já foi aceita: falha aqui só fica no log.
    async fn depois_da_troca(&self, jid: &str, id: String, jpeg: Option<Vec<u8>>) {
        let id = if jpeg.is_some() { id } else { String::new() };
        if let Some(jpeg) = jpeg
            && let Some(caminho) = self.caminho(&id)
            && let Err(erro) = self.gravar_arquivo(&caminho, jpeg).await
        {
            log::warn!("erro ao guardar a foto nova de {jid}: {erro}");
        }
        let agora = self.servico.relogio().agora().as_second();
        self.gravar_id_ou_avisar(jid, &id, agora).await;
        self.servico.publicar_conversa(jid);
    }

    /// O que está guardado: a foto ou o "sem foto" dentro da validade, ou o que sobrou.
    async fn do_cache(&self, jid: &str) -> Result<Cache, ErroFoto> {
        let (id, buscada_em) = self.foto_de(jid).await?;
        let agora = self.servico.relogio().agora().as_second();
        let valida = buscada_em != 0 && agora - buscada_em < VALIDADE_FOTO;
        if valida && id.is_empty() {
            return Ok(Cache::SemFoto);
        }
        let guardada = self.no_disco(&id).await?;
        Ok(match guardada {
            Some(caminho) if valida => Cache::Valida(caminho),
            guardada => Cache::Fora { id, guardada },
        })
    }

    async fn no_disco(&self, id: &str) -> Result<Option<PathBuf>, ErroFoto> {
        let Some(caminho) = self.caminho(id) else {
            return Ok(None);
        };
        let existe = caminho.clone();
        let no_disco = bloqueio(move || existe.try_exists()).await?;
        Ok(no_disco.then_some(caminho))
    }

    async fn foto_de(&self, jid: &str) -> Result<(String, i64), ErroFoto> {
        let j = jid.to_owned();
        Ok(self.servico.banco().ler(move |h| h.foto_de(&j)).await?)
    }

    async fn gravar_id_ou_avisar(&self, jid: &str, id: &str, agora: i64) {
        let (j, i) = (jid.to_owned(), id.to_owned());
        if let Err(erro) = self
            .servico
            .banco()
            .usar(move |h| h.definir_foto(&j, &i, agora))
            .await
        {
            log::warn!("erro ao gravar a foto de {jid}: {erro}");
        }
    }

    /// Grava a foto de forma atômica e só para o dono, e apaga os temporários abandonados por
    /// uma gravação que não terminou (processo morto, disco cheio).
    async fn gravar_arquivo(&self, caminho: &Path, dados: Vec<u8>) -> Result<(), ErroFoto> {
        let pasta = self.pasta.clone();
        let destino = caminho.to_path_buf();
        let agora = arquivo::instante(self.servico.relogio().agora());
        Ok(bloqueio(move || {
            arquivo::varrer(&pasta, &[GRAVANDO], agora, |_| false);
            arquivo::gravar(&destino, GRAVANDO, &dados, None)
        })
        .await?)
    }

    /// O arquivo da foto com o ID; `None` quando o ID não serve de nome de arquivo.
    fn caminho(&self, id: &str) -> Option<PathBuf> {
        id_valido(id).then(|| self.pasta.join(format!("{id}.jpg")))
    }

    /// Espera a vez de consultar a conversa: quem chega durante a consulta de outra busca espera
    /// ela terminar.
    async fn vez_da_conversa(&self, jid: &str) -> VezDaConversa<'_> {
        let trava = Arc::clone(self.travar_consultas().entry(jid.to_owned()).or_default());
        VezDaConversa {
            interno: self,
            jid: jid.to_owned(),
            _vez: trava.lock_owned().await,
        }
    }

    /// Espera a vez na fila das consultas: no máximo uma por [`INTERVALO`]. A vez se toma ao
    /// sair; quem desiste enquanto dorme não deixa vez reservada.
    async fn esperar_vez(&self) {
        loop {
            let livre = {
                let mut proxima = self
                    .proxima_vez
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                let agora = Instant::now();
                match *proxima {
                    Some(livre) if livre > agora => livre,
                    _ => {
                        *proxima = Some(agora + INTERVALO);
                        return;
                    }
                }
            };
            tokio::time::sleep_until(livre).await;
        }
    }

    fn travar_buscando(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        // O conjunto só marca as buscas: um pânico no meio não deixa estado pela metade.
        self.buscando.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn travar_consultas(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<String, Arc<tokio::sync::Mutex<()>>>> {
        // O mapa só guarda as travas: um pânico no meio não deixa estado pela metade.
        self.consultas
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for VezDaConversa<'_> {
    fn drop(&mut self) {
        // Sai do mapa a trava que ninguém mais espera: a desta conversa, segura só pelo mapa e
        // por esta vez, e a de quem desistiu de esperar depois que a vez anterior saiu.
        self.interno.travar_consultas().retain(|jid, trava| {
            let presos = if *jid == self.jid { 2 } else { 1 };
            Arc::strong_count(trava) > presos
        });
    }
}

impl Drop for FimDaBusca {
    fn drop(&mut self) {
        self.interno.travar_buscando().remove(&self.jid);
    }
}

/// O JID da conversa, com o servidor obrigatório.
fn jid_de(jid: &str) -> Result<Jid, ErroFoto> {
    jid.contains('@')
        .then(|| jid.parse::<Jid>().ok())
        .flatten()
        .ok_or_else(|| ErroFoto::JidInvalido(jid.to_owned()))
}

/// O grupo da conversa; outra conversa é [`ErroFoto::NaoEGrupo`].
fn grupo_de(conversa: &str) -> Result<Jid, ErroFoto> {
    conversa
        .parse::<Jid>()
        .ok()
        .filter(|j| j.server == Server::Group)
        .ok_or(ErroFoto::NaoEGrupo)
}

/// Se o ID da foto serve de nome de arquivo: até 64 letras, dígitos, `_` e `-`. Impede que um ID
/// vindo de fora vire caminho arbitrário.
fn id_valido(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// O [`tarefa::bloqueio`] das fotos: o cancelamento vira falha de E/S.
async fn bloqueio<T, F>(f: F) -> io::Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> io::Result<T> + Send + 'static,
{
    tarefa::bloqueio(f).await.unwrap_or_else(|| {
        Err(io::Error::other(
            "o acesso às fotos foi cancelado com o serviço encerrando",
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_de_foto_so_vira_nome_de_arquivo_quando_e_seguro() {
        assert!(id_valido("1689876543"));
        assert!(id_valido("abc_DEF-123"));
        assert!(!id_valido(""));
        assert!(!id_valido(&"a".repeat(65)));
        assert!(!id_valido("../x"));
        assert!(!id_valido("a.b"));
    }
}
