//! O preparo da foto que vai ao WhatsApp: recorte quadrado no centro e JPEG 640x640 pelo ffmpeg.

use std::ffi::OsStr;
use std::io::Write;
use std::process::Stdio;
use std::time::Duration;

use thiserror::Error;

use zap_motor_contrato::async_trait;

use crate::arquivo::Temporario;

/// Prazo do ffmpeg.
const PRAZO: Duration = Duration::from_secs(120);

/// A imagem não pôde ser preparada (formato que o ffmpeg não lê, arquivo truncado).
#[derive(Debug, Error)]
#[error("{0}")]
pub struct ErroPreparo(String);

/// Prepara a imagem recebida para virar foto de perfil ou de grupo.
#[async_trait]
pub trait PreparadorFoto: Send + Sync {
    /// O JPEG pronto para o WhatsApp.
    ///
    /// # Errors
    ///
    /// [`ErroPreparo`] quando a imagem não pôde ser lida ou convertida.
    async fn preparar(&self, dados: Vec<u8>) -> Result<Vec<u8>, ErroPreparo>;
}

/// O [`PreparadorFoto`] pelo ffmpeg: recorta o centro e reduz para 640x640 em JPEG, como o
/// WhatsApp pede.
#[derive(Debug, Clone, Copy, Default)]
pub struct FotoQuadrada;

impl ErroPreparo {
    /// O erro com a mensagem dada.
    pub fn new(mensagem: impl Into<String>) -> Self {
        Self(mensagem.into())
    }
}

/// Grava a entrada do ffmpeg (a foto, o vídeo, o áudio) num temporário só do dono, na pasta
/// temporária do sistema, fora do runtime. Soltar o temporário apaga o arquivo.
///
/// # Errors
///
/// [`ErroPreparo`] quando o temporário não pôde ser criado ou gravado.
pub(crate) async fn gravar_entrada(
    dados: Vec<u8>,
    nome: &'static str,
) -> Result<Temporario, ErroPreparo> {
    let gravar = move || -> std::io::Result<Temporario> {
        let (temporario, mut arquivo) =
            Temporario::criar(&std::env::temp_dir(), "preparando", nome)?;
        arquivo.write_all(&dados)?;
        Ok(temporario)
    };
    tokio::task::spawn_blocking(gravar)
        .await
        .map_err(|erro| ErroPreparo::new(format!("gravando a entrada: {erro}")))?
        .map_err(|erro| ErroPreparo::new(format!("gravando a entrada: {erro}")))
}

#[async_trait]
impl PreparadorFoto for FotoQuadrada {
    async fn preparar(&self, dados: Vec<u8>) -> Result<Vec<u8>, ErroPreparo> {
        let entrada = gravar_entrada(dados, "foto").await?;
        let saida = rodar(
            "ffmpeg",
            [
                "-v".as_ref(),
                "error".as_ref(),
                "-i".as_ref(),
                entrada.caminho().as_os_str(),
                "-vf".as_ref(),
                r"crop=min(iw\,ih):min(iw\,ih),scale=640:640".as_ref(),
                "-frames:v".as_ref(),
                "1".as_ref(),
                "-q:v".as_ref(),
                "3".as_ref(),
                "-f".as_ref(),
                "image2".as_ref(),
                "-c:v".as_ref(),
                "mjpeg".as_ref(),
                "pipe:1".as_ref(),
            ],
        )
        .await;
        drop(entrada);
        saida
    }
}

/// `CREATE_NO_WINDOW`: o programa de console roda sem abrir janela.
#[cfg(windows)]
const SEM_JANELA: u32 = 0x0800_0000;

/// Roda o programa (ffmpeg ou ffprobe) com o prazo de 2 min e devolve a saída padrão. O processo
/// morre junto com o futuro.
///
/// # Errors
///
/// [`ErroPreparo`] quando o programa não roda, passa do prazo ou termina com erro, com o que ele
/// escreveu no erro padrão.
pub(crate) async fn rodar<A: AsRef<OsStr>>(
    programa: &str,
    argumentos: impl IntoIterator<Item = A>,
) -> Result<Vec<u8>, ErroPreparo> {
    let mut comando = tokio::process::Command::new(programa);
    comando
        .args(argumentos)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    // O serviço roda sem console no Windows: sem esta marca, cada ffmpeg abriria uma janela.
    #[cfg(windows)]
    comando.creation_flags(SEM_JANELA);
    let saida = tokio::time::timeout(PRAZO, comando.output())
        .await
        .map_err(|_| ErroPreparo::new(format!("{programa}: passou do prazo de 2 min")))?
        .map_err(|erro| ErroPreparo::new(format!("{programa}: {erro}")))?;
    if !saida.status.success() {
        return Err(ErroPreparo::new(format!(
            "{programa}: {}: {}",
            saida.status,
            String::from_utf8_lossy(&saida.stderr).trim()
        )));
    }
    Ok(saida.stdout)
}
