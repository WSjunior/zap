//! Foto de perfil da conta dos agentes, pelo socket privado da conta: ler a foto atual e trocá-la,
//! com cópia da anterior e conferência do ID novo no WhatsApp.

use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use image::{ImageFormat, ImageReader};

use zap_api::FotoPerfilSalva;
use zap_motor_contrato::{AlvoFoto, ConsultaFoto, ErroMotor, InfoFoto, Motor, TamanhoFoto};

use super::{ErroAcao, invalido};
use crate::fotos::{BaixadorFoto, BaixadorHttp};
use crate::servico::Servico;

/// Tamanho máximo da foto recebida e da baixada (2 MiB).
const LIMITE: u64 = 2 << 20;

/// Prazo da leitura da foto atual.
const PRAZO_LEITURA: Duration = Duration::from_secs(30);

/// Prazo da troca, do backup à conferência.
const PRAZO_TROCA: Duration = Duration::from_secs(60);

/// Lado mínimo e máximo, em pixels, da foto quadrada aceita.
const LADO: std::ops::RangeInclusive<u32> = 96..=640;

/// A foto da conta dos agentes, para o `GET /perfil/foto` e o `PUT /perfil/foto` do socket.
///
/// Só a própria conta: nenhum pedido escolhe o JID. Clonar é barato e compartilha a trava das
/// trocas.
#[derive(Clone)]
pub struct PerfilAgentes {
    servico: Servico,
    backups: PathBuf,
    baixador: Arc<dyn BaixadorFoto>,
    /// Uma troca por vez.
    troca: Arc<tokio::sync::Mutex<()>>,
}

/// A foto atual da conta: o ID no WhatsApp (o cabeçalho `X-Profile-Picture-ID`) e o JPEG.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FotoAgentes {
    /// ID da foto no WhatsApp.
    pub id: String,
    /// A imagem, em JPEG.
    pub jpeg: Vec<u8>,
}

impl PerfilAgentes {
    /// A foto da conta do serviço, com as cópias da anterior em `backups` (a `perfil-backups`
    /// da pasta da conta) e o download pela rede ([`BaixadorHttp`]).
    pub fn novo(servico: Servico, backups: PathBuf) -> Self {
        Self {
            servico,
            backups,
            baixador: Arc::new(BaixadorHttp::default()),
            troca: Arc::default(),
        }
    }

    /// Troca o download da foto.
    #[must_use]
    pub fn com_baixador(mut self, baixador: Arc<dyn BaixadorFoto>) -> Self {
        self.baixador = baixador;
        self
    }

    /// A foto atual da conta, ou `None` sem foto (o servidor responde 404).
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Motor`] quando a consulta ou o download falha, e [`ErroAcao::Prazo`] depois
    /// de 30 s.
    pub async fn foto(&self) -> Result<Option<FotoAgentes>, ErroAcao> {
        tokio::time::timeout(PRAZO_LEITURA, self.ler())
            .await
            .unwrap_or(Err(ErroAcao::Prazo(PRAZO_LEITURA)))
    }

    /// Troca a foto da conta por `jpeg`: guarda a anterior em `backups`, troca e confere que o
    /// WhatsApp devolve o ID novo. Uma troca por vez.
    ///
    /// # Errors
    ///
    /// - [`ErroAcao::Invalido`]: acima de 2 MB, ou não é um JPEG quadrado de 96 a 640 pixels;
    ///   nada foi pedido.
    /// - [`ErroAcao::Motor`]: a foto anterior não pôde ser lida para o backup (nada foi
    ///   trocado), a troca falhou com resultado incerto, ou o ID lido depois não confirma a
    ///   troca; nos dois últimos, conferir antes de repetir.
    /// - [`ErroAcao::Disco`]: o backup não pôde ser gravado; nada foi trocado.
    /// - [`ErroAcao::Prazo`]: passou de 60 s; a troca pode ter acontecido.
    pub async fn trocar_foto(&self, jpeg: Vec<u8>) -> Result<FotoPerfilSalva, ErroAcao> {
        let _troca = self.troca.lock().await;
        validar_jpeg(&jpeg)?;
        tokio::time::timeout(PRAZO_TROCA, self.trocar(jpeg))
            .await
            .unwrap_or(Err(ErroAcao::Prazo(PRAZO_TROCA)))
    }

    async fn ler(&self) -> Result<Option<FotoAgentes>, ErroAcao> {
        let Some(info) = self.atual().await.map_err(ErroAcao::Motor)? else {
            return Ok(None);
        };
        let jpeg = self.baixar(&info.url).await.map_err(ErroAcao::Motor)?;
        Ok(Some(FotoAgentes { id: info.id, jpeg }))
    }

    async fn trocar(&self, jpeg: Vec<u8>) -> Result<FotoPerfilSalva, ErroAcao> {
        let anterior = self
            .atual()
            .await
            .map_err(|erro| ErroAcao::Motor(ErroMotor::Motor(format!("backup: {erro}"))))?;
        let backup = match anterior {
            Some(info) => {
                let foto = self
                    .baixar(&info.url)
                    .await
                    .map_err(|erro| ErroAcao::Motor(ErroMotor::Motor(format!("backup: {erro}"))))?;
                let pasta = self.backups.clone();
                let instante = self.servico.relogio().agora().as_nanosecond();
                tokio::task::spawn_blocking(move || {
                    guardar_backup(&pasta, &foto, &info.id, instante)
                })
                .await
                .map_err(std::io::Error::other)??
            }
            None => String::new(),
        };
        let id = self
            .motor()
            .definir_foto(&AlvoFoto::Propria, jpeg)
            .await
            .map_err(|erro| {
                ErroAcao::Motor(ErroMotor::Motor(format!(
                    "atualização falhou ou resultado incerto; verificar antes de repetir: {erro}"
                )))
            })?;
        let confirmada = matches!(self.atual().await, Ok(Some(info)) if info.id == id);
        if !confirmada {
            return Err(ErroAcao::Motor(ErroMotor::Motor(
                "atualização aceita, mas leitura remota não confirmou ID; não repetir".to_owned(),
            )));
        }
        Ok(FotoPerfilSalva {
            id,
            verificado: true,
            backup,
        })
    }

    fn motor(&self) -> &dyn Motor {
        self.servico.motor()
    }

    /// A foto atual da conta no WhatsApp; `None` sem foto.
    async fn atual(&self) -> Result<Option<InfoFoto>, ErroMotor> {
        let eu = self.motor().eu().ok_or(ErroMotor::SemSessao)?.to_non_ad();
        match self
            .motor()
            .buscar_foto(&eu, TamanhoFoto::Completa, None)
            .await
        {
            Ok(ConsultaFoto::Encontrada(info)) => Ok(Some(info)),
            Ok(ConsultaFoto::Inalterada) | Err(ErroMotor::FotoNaoDefinida) => Ok(None),
            Err(erro) => Err(erro),
        }
    }

    async fn baixar(&self, url: &str) -> Result<Vec<u8>, ErroMotor> {
        let (baixador, url) = (Arc::clone(&self.baixador), url.to_owned());
        tokio::task::spawn_blocking(move || baixador.baixar(&url, LIMITE))
            .await
            .map_err(|erro| ErroMotor::Motor(erro.to_string()))?
            .map_err(|erro| ErroMotor::Motor(format!("download foto: {erro}")))
    }
}

/// A foto recebida é um JPEG quadrado de 96 a 640 pixels, até 2 MB, que decodifica inteiro.
fn validar_jpeg(jpeg: &[u8]) -> Result<(), ErroAcao> {
    if u64::try_from(jpeg.len()).unwrap_or(u64::MAX) > LIMITE {
        return Err(invalido("foto excede 2 MB"));
    }
    let leitor = || ImageReader::with_format(Cursor::new(jpeg), ImageFormat::Jpeg);
    let quadrada = leitor()
        .into_dimensions()
        .is_ok_and(|(largura, altura)| largura == altura && LADO.contains(&largura));
    if !quadrada {
        return Err(invalido("JPEG quadrado de 96 a 640 pixels obrigatório"));
    }
    leitor()
        .decode()
        .map(drop)
        .map_err(|_| invalido("JPEG inválido"))
}

/// Grava a foto anterior em `pasta` (criada com 0700) num arquivo novo, nomeado pelo ID dela e
/// pelo instante; devolve o caminho.
fn guardar_backup(pasta: &Path, foto: &[u8], id: &str, instante: i128) -> std::io::Result<String> {
    use std::os::unix::fs::DirBuilderExt as _;

    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(pasta)?;
    let id: String = id.chars().filter(char::is_ascii_alphanumeric).collect();
    let caminho = pasta.join(format!("previous-{id}-{instante}.jpg"));
    let mut arquivo = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&caminho)?;
    arquivo.write_all(foto)?;
    arquivo.sync_all()?;
    Ok(caminho.to_string_lossy().into_owned())
}
