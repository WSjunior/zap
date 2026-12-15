//! O preparo da mídia antes do envio: dimensões e miniatura da imagem, aqui mesmo; duração,
//! dimensões e quadro do vídeo e a conversão da voz, pelo ffmpeg e pelo ffprobe, como processos
//! externos.

use std::ffi::OsString;
use std::path::Path;

use image::DynamicImage;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;

use zap_motor_contrato::async_trait;

use crate::fotos::{ErroPreparo, gravar_entrada, rodar};

/// Maior lado da miniatura embutida na mensagem, como o WhatsApp manda.
const LADO_MINIATURA: u32 = 100;

/// Níveis da forma de onda da voz.
const NIVEIS_ONDA: usize = 64;

/// O que a mensagem de mídia leva além do arquivo: dimensões, duração e a miniatura JPEG (a
/// imagem desfocada que aparece antes de baixar). Zero e vazio quando não se sabe.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Preparada {
    /// Largura em pixels.
    pub largura: u32,
    /// Altura em pixels.
    pub altura: u32,
    /// Duração em segundos.
    pub duracao: u32,
    /// A miniatura JPEG.
    pub miniatura: Vec<u8>,
}

/// A gravação do microfone convertida em mensagem de voz.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Voz {
    /// O áudio em Ogg/Opus mono.
    pub ogg: Vec<u8>,
    /// Duração em segundos.
    pub segundos: u32,
    /// A forma de onda: 64 níveis de 0 a 100; vazia quando o áudio não pôde ser lido.
    pub onda: Vec<u8>,
}

/// Prepara vídeo e voz para o envio. A implementação de produção é [`Ffmpeg`]; os testes trocam
/// por um dublê.
#[async_trait]
pub trait PreparadorMidia: Send + Sync {
    /// Duração, dimensões e o quadro da miniatura do vídeo; sem o ffmpeg, tudo vazio (o WhatsApp
    /// aceita o vídeo sem esses dados).
    async fn video(&self, dados: Vec<u8>) -> Preparada;

    /// Converte a gravação do navegador (WebM/Opus) em mensagem de voz.
    ///
    /// # Errors
    ///
    /// [`ErroPreparo`] quando a conversão falha.
    async fn voz(&self, dados: Vec<u8>) -> Result<Voz, ErroPreparo>;
}

/// O [`PreparadorMidia`] pelo ffmpeg e pelo ffprobe, para o vídeo e a voz.
#[derive(Debug, Clone, Copy, Default)]
pub struct Ffmpeg;

#[async_trait]
impl PreparadorMidia for Ffmpeg {
    async fn video(&self, dados: Vec<u8>) -> Preparada {
        let Ok(entrada) = gravar_entrada(dados, "video").await else {
            return Preparada::default();
        };
        let mut preparada = Preparada::default();
        if let Some(sondagem) = sondar(entrada.caminho()).await {
            preparada.duracao = segundos_de(&sondagem);
            if let Some((largura, altura)) = dimensoes_do_video(&sondagem) {
                preparada.largura = largura;
                preparada.altura = altura;
            }
        }
        let escala = format!(
            "scale='if(gt(iw,ih),{LADO_MINIATURA},-2)':'if(gt(iw,ih),-2,{LADO_MINIATURA})'"
        );
        let quadro = rodar(
            "ffmpeg",
            argumentos(
                &["-loglevel", "error"],
                entrada.caminho(),
                &[
                    "-frames:v",
                    "1",
                    "-vf",
                    &escala,
                    "-f",
                    "image2",
                    "-c:v",
                    "mjpeg",
                    "pipe:1",
                ],
            ),
        )
        .await;
        if let Ok(quadro) = quadro {
            preparada.miniatura = quadro;
        }
        preparada
    }

    async fn voz(&self, dados: Vec<u8>) -> Result<Voz, ErroPreparo> {
        let entrada = gravar_entrada(dados, "voz").await?;
        let caminho = entrada.caminho();
        let ogg = rodar(
            "ffmpeg",
            argumentos(
                &["-loglevel", "error"],
                caminho,
                &[
                    "-vn",
                    "-ac",
                    "1",
                    "-c:a",
                    "libopus",
                    "-b:a",
                    "32k",
                    "-application",
                    "voip",
                    "-f",
                    "ogg",
                    "pipe:1",
                ],
            ),
        )
        .await
        .map_err(|erro| ErroPreparo::new(format!("convertendo a gravação: {erro}")))?;
        let mut segundos = sondar(caminho).await.map_or(0, |s| segundos_de(&s));
        let pcm = rodar(
            "ffmpeg",
            argumentos(
                &["-loglevel", "error"],
                caminho,
                &["-ac", "1", "-ar", "8000", "-f", "s16le", "pipe:1"],
            ),
        )
        .await;
        let mut onda = Vec::new();
        if let Ok(pcm) = pcm {
            onda = forma_de_onda(&pcm, NIVEIS_ONDA);
            if segundos == 0 {
                segundos = u32::try_from(pcm.len() / 2 / 8000 + 1).unwrap_or(u32::MAX);
            }
        }
        Ok(Voz {
            ogg,
            segundos,
            onda,
        })
    }
}

/// Dimensões e miniatura da imagem; formato desconhecido segue sem elas. Decodificar pesa:
/// chame fora do executor.
pub(crate) fn preparar_imagem(dados: &[u8]) -> Preparada {
    let Ok(imagem) = image::load_from_memory(dados) else {
        return Preparada::default();
    };
    Preparada {
        largura: imagem.width(),
        altura: imagem.height(),
        duracao: 0,
        miniatura: miniatura_jpeg(&imagem),
    }
}

/// Reduz por amostragem simples (vizinho mais próximo), que basta para 100 px, e codifica em
/// JPEG de qualidade 60.
fn miniatura_jpeg(imagem: &DynamicImage) -> Vec<u8> {
    let (largura, altura) = (u64::from(imagem.width()), u64::from(imagem.height()));
    if largura == 0 || altura == 0 {
        return Vec::new();
    }
    let lado = u64::from(LADO_MINIATURA);
    let (nova_largura, nova_altura) = if altura > largura {
        (lado * largura / altura, lado)
    } else {
        (lado, lado * altura / largura)
    };
    let tamanho = |v: u64| u32::try_from(v.max(1)).unwrap_or(LADO_MINIATURA);
    let pequena = imagem
        .resize_exact(
            tamanho(nova_largura),
            tamanho(nova_altura),
            FilterType::Nearest,
        )
        .to_rgb8();
    let mut saida = Vec::new();
    match JpegEncoder::new_with_quality(&mut saida, 60).encode_image(&pequena) {
        Ok(()) => saida,
        Err(_) => Vec::new(),
    }
}

/// Os argumentos do ffmpeg com a entrada no meio: `antes`, `-i <caminho>`, `depois`.
fn argumentos(antes: &[&str], caminho: &Path, depois: &[&str]) -> Vec<OsString> {
    let mut todos: Vec<OsString> = antes.iter().map(OsString::from).collect();
    todos.push("-i".into());
    todos.push(caminho.into());
    todos.extend(depois.iter().map(OsString::from));
    todos
}

/// O que o ffprobe diz do arquivo, ou `None` quando ele falha.
async fn sondar(caminho: &Path) -> Option<serde_json::Value> {
    let saida = rodar(
        "ffprobe",
        [
            OsString::from("-v"),
            "error".into(),
            "-print_format".into(),
            "json".into(),
            "-show_format".into(),
            "-show_streams".into(),
            caminho.into(),
        ],
    )
    .await
    .ok()?;
    serde_json::from_slice(&saida).ok()
}

/// A duração em segundos inteiros, arredondada; menos de um segundo conta como um.
fn segundos_de(sondagem: &serde_json::Value) -> u32 {
    let duracao = sondagem["format"]["duration"]
        .as_str()
        .and_then(|d| d.parse::<f64>().ok())
        .unwrap_or(0.0);
    if duracao > 0.0 && duracao < 1.0 {
        return 1;
    }
    // `as` satura: negativo e NaN viram 0, e o que passa do `u32` fica no máximo.
    (duracao + 0.5) as u32
}

/// Largura e altura do primeiro fluxo de vídeo.
fn dimensoes_do_video(sondagem: &serde_json::Value) -> Option<(u32, u32)> {
    let fluxo = sondagem["streams"]
        .as_array()?
        .iter()
        .find(|f| f["codec_type"] == "video")?;
    let lado = |campo: &str| {
        fluxo[campo]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(0)
    };
    Some((lado("width"), lado("height")))
}

/// Reduz o áudio (PCM 16 bits) a `niveis` picos, normalizados de 0 a 100.
fn forma_de_onda(pcm: &[u8], niveis: usize) -> Vec<u8> {
    let amostras = pcm.len() / 2;
    let mut onda = vec![0; niveis];
    if amostras == 0 {
        return onda;
    }
    let mut picos = vec![0_u32; niveis];
    let mut maior = 1_u32;
    for (i, par) in pcm.as_chunks::<2>().0.iter().enumerate() {
        let valor = u32::from(i16::from_le_bytes(*par).unsigned_abs());
        let faixa = i * niveis / amostras;
        picos[faixa] = picos[faixa].max(valor);
        maior = maior.max(valor);
    }
    for (nivel, pico) in onda.iter_mut().zip(picos) {
        *nivel = u8::try_from(pico * 100 / maior).unwrap_or(100);
    }
    onda
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(largura: u32, altura: u32) -> Vec<u8> {
        let imagem = image::RgbaImage::from_pixel(largura, altura, image::Rgba([1, 2, 100, 255]));
        let mut saida = std::io::Cursor::new(Vec::new());
        imagem
            .write_to(&mut saida, image::ImageFormat::Png)
            .expect("gerar PNG");
        saida.into_inner()
    }

    #[test]
    fn preparar_imagem() {
        let p = super::preparar_imagem(&png(400, 200));
        assert_eq!((p.largura, p.altura), (400, 200), "dimensões");
        let mini = image::load_from_memory(&p.miniatura).expect("miniatura JPEG");
        assert_eq!((mini.width(), mini.height()), (100, 50), "miniatura");

        let desconhecido = super::preparar_imagem("não é imagem".as_bytes());
        assert_eq!(
            desconhecido,
            Preparada::default(),
            "formato desconhecido segue sem miniatura"
        );
    }

    #[test]
    fn forma_de_onda_normaliza_pelo_maior_pico() {
        // Quatro amostras em duas faixas: picos 100 e 400 (o negativo conta pelo módulo).
        let pcm: Vec<u8> = [100_i16, -50, 20, -400]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        assert_eq!(forma_de_onda(&pcm, 2), vec![25, 100]);
        assert_eq!(forma_de_onda(&[], 3), vec![0, 0, 0], "sem áudio, tudo zero");
    }

    #[test]
    fn segundos_arredonda_e_nunca_zera_o_audio_curto() {
        let com = |d: &str| serde_json::json!({ "format": { "duration": d } });
        assert_eq!(segundos_de(&com("0.3")), 1);
        assert_eq!(segundos_de(&com("2.4")), 2);
        assert_eq!(segundos_de(&com("2.5")), 3);
        assert_eq!(segundos_de(&serde_json::json!({})), 0, "sem duração");
    }

    #[test]
    fn dimensoes_vem_do_primeiro_fluxo_de_video() {
        let sondagem = serde_json::json!({ "streams": [
            { "codec_type": "audio" },
            { "codec_type": "video", "width": 320, "height": 240 },
        ]});
        assert_eq!(dimensoes_do_video(&sondagem), Some((320, 240)));
        assert_eq!(
            dimensoes_do_video(&serde_json::json!({ "streams": [] })),
            None
        );
    }
}
