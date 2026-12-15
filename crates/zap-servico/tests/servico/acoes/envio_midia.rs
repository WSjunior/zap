//! Envio de mídia e preparo pelo ffmpeg.

use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

use zap_motor_contrato::{MidiaEnviada, async_trait};
use zap_servico::{EnvioMidia, ErroAcao, ErroPreparo, Ffmpeg, Preparada, PreparadorMidia, Voz};

use super::{AmbienteAcoes, recebida};
use crate::apoio::{GRUPO, MARCOS};

/// A resposta do CDN ao subir o arquivo.
fn subida() -> MidiaEnviada {
    MidiaEnviada {
        url: "https://mmg.whatsapp.net/v/enviado".to_owned(),
        direct_path: "/v/enviado".to_owned(),
        chave: [1; 32],
        sha256_cifrado: [2; 32],
        sha256: [3; 32],
        tamanho: 10,
        chave_em: 1,
    }
}

/// Um PNG de `largura` x `altura`.
fn png(largura: u32, altura: u32) -> Vec<u8> {
    let imagem = image::RgbaImage::from_fn(largura, altura, |x, y| {
        image::Rgba([
            u8::try_from(x % 256).unwrap_or(0),
            u8::try_from(y % 256).unwrap_or(0),
            100,
            255,
        ])
    });
    let mut saida = Cursor::new(Vec::new());
    imagem
        .write_to(&mut saida, image::ImageFormat::Png)
        .expect("gerar PNG");
    saida.into_inner()
}

fn envio(tipo: &str, mime: &str, nome: &str, dados: &[u8]) -> EnvioMidia {
    EnvioMidia {
        tipo: tipo.to_owned(),
        mime: mime.to_owned(),
        nome: nome.to_owned(),
        dados: dados.to_vec(),
        ..EnvioMidia::default()
    }
}

#[tokio::test]
async fn enviar_midia() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.salvar(zap_historico::Mensagem {
        texto: "manda a foto".to_owned(),
        ..recebida(GRUPO, "Q1", MARCOS, 1)
    });
    ambiente.motor.programar(
        "subir_midia",
        Ok::<_, zap_motor_contrato::ErroMotor>(subida()),
    );
    ambiente.motor.programar(
        "subir_midia",
        Ok::<_, zap_motor_contrato::ErroMotor>(subida()),
    );

    let ui = ambiente
        .acoes
        .enviar_midia(
            GRUPO,
            EnvioMidia {
                legenda: "olha".to_owned(),
                cita_id: "Q1".to_owned(),
                ..envio("imagem", "image/png", "", &png(40, 20))
            },
        )
        .await
        .expect("enviar imagem");

    let enviada = &ambiente.enviadas()[0];
    let img = enviada
        .image_message
        .as_option()
        .expect("mensagem de imagem");
    assert_eq!(img.caption.as_deref(), Some("olha"));
    assert_eq!(img.direct_path.as_deref(), Some("/v/enviado"));
    assert_eq!(img.width, Some(40));
    assert!(
        !img.jpeg_thumbnail.clone().unwrap_or_default().is_empty(),
        "miniatura"
    );
    assert_eq!(
        img.context_info
            .as_option()
            .and_then(|c| c.stanza_id.as_deref()),
        Some("Q1")
    );
    assert!(ambiente.chamadas("subir_midia")[0].contains("Imagem"));
    assert_eq!(ui.tipo, "imagem");
    assert_eq!(ui.midia.as_ref().map(|m| m.largura), Some(40));
    assert_eq!(ui.texto, "olha");
    assert_eq!(ui.estado, "enviada");
    ambiente
        .midias
        .obter(GRUPO, &ui.id, false)
        .await
        .expect("o arquivo enviado já fica no cache, sem baixar de volta");
    assert!(ambiente.chamadas("baixar_midia").is_empty());

    ambiente
        .acoes
        .enviar_midia(
            GRUPO,
            envio("documento", "application/pdf", "nota.pdf", b"%PDF"),
        )
        .await
        .expect("documento");
    let doc = ambiente.enviadas()[1]
        .document_message
        .clone()
        .into_option();
    assert_eq!(doc.and_then(|d| d.file_name), Some("nota.pdf".to_owned()));
    assert!(ambiente.chamadas("subir_midia")[1].contains("Documento"));

    let vazio = ambiente
        .acoes
        .enviar_midia(GRUPO, envio("imagem", "", "", b""))
        .await;
    assert!(
        matches!(vazio, Err(ErroAcao::Invalido(_))),
        "arquivo vazio: {vazio:?}"
    );
    let desconhecido = ambiente
        .acoes
        .enviar_midia(GRUPO, envio("planilha", "", "", b"x"))
        .await;
    assert!(
        matches!(desconhecido, Err(ErroAcao::Invalido(_))),
        "tipo desconhecido: {desconhecido:?}"
    );
}

#[tokio::test]
async fn audio_ogg_vai_com_codec_opus() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.motor.programar(
        "subir_midia",
        Ok::<_, zap_motor_contrato::ErroMotor>(subida()),
    );
    ambiente.motor.programar(
        "subir_midia",
        Ok::<_, zap_motor_contrato::ErroMotor>(subida()),
    );

    ambiente
        .acoes
        .enviar_midia(GRUPO, envio("audio", "audio/ogg", "aviso.ogg", b"OggS"))
        .await
        .expect("áudio ogg");
    ambiente
        .acoes
        .enviar_midia(GRUPO, envio("audio", "audio/mpeg", "musica.mp3", b"ID3"))
        .await
        .expect("áudio mp3");

    let mime = |i: usize| {
        ambiente.enviadas()[i]
            .audio_message
            .as_option()
            .and_then(|a| a.mimetype.clone())
    };
    assert_eq!(mime(0).as_deref(), Some("audio/ogg; codecs=opus"));
    assert_eq!(mime(1).as_deref(), Some("audio/mpeg"), "mp3 fica como está");
}

#[tokio::test]
async fn voz_vai_convertida_como_ptt_com_forma_de_onda() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.motor.programar(
        "subir_midia",
        Ok::<_, zap_motor_contrato::ErroMotor>(subida()),
    );

    let ui = ambiente
        .acoes
        .enviar_midia(GRUPO, envio("voz", "audio/webm", "", b"webm"))
        .await
        .expect("voz");

    let audio = ambiente.enviadas()[0]
        .audio_message
        .clone()
        .into_option()
        .expect("áudio");
    assert_eq!(audio.mimetype.as_deref(), Some("audio/ogg; codecs=opus"));
    assert_eq!(audio.ptt, Some(true));
    assert_eq!(audio.seconds, Some(3), "duração do preparo");
    assert_eq!(audio.waveform.map(|o| o.len()), Some(64));
    assert!(
        ambiente.chamadas("subir_midia")[0].starts_with("(4, Audio)"),
        "sobe o Ogg convertido: {:?}",
        ambiente.chamadas("subir_midia")
    );
    assert_eq!(ui.tipo, "audio", "a voz entra no histórico como áudio");
}

#[tokio::test]
async fn preparar_voz() {
    let webm = gerar_com_ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=300:duration=2",
        "-c:a",
        "libopus",
        "-f",
        "webm",
        "pipe:1",
    ]);

    let voz = Ffmpeg.voz(webm).await.expect("converter");

    assert!(voz.ogg.starts_with(b"OggS"), "deveria virar Ogg");
    assert!((1..=3).contains(&voz.segundos), "duração: {}", voz.segundos);
    assert_eq!(voz.onda.len(), 64, "forma de onda com 64 níveis");
    assert!(
        voz.onda.iter().all(|v| *v <= 100),
        "nível acima de 100: {:?}",
        voz.onda
    );
}

#[tokio::test]
async fn preparar_video() {
    let mp4 = gerar_com_ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc=duration=2:size=320x240:rate=10",
        "-pix_fmt",
        "yuv420p",
        "-movflags",
        "frag_keyframe+empty_moov",
        "-f",
        "mp4",
        "pipe:1",
    ]);

    let p = Ffmpeg.video(mp4).await;

    assert_eq!((p.largura, p.altura), (320, 240));
    assert!(p.duracao >= 1, "duração: {}", p.duracao);
    assert!(!p.miniatura.is_empty(), "miniatura");
}

/// A saída do ffmpeg com os argumentos. O serviço exige o ffmpeg na máquina: sem ele o teste
/// falha, em vez de pular.
fn gerar_com_ffmpeg(argumentos: &[&str]) -> Vec<u8> {
    let saida = std::process::Command::new("ffmpeg")
        .args(["-loglevel", "error"])
        .args(argumentos)
        .output()
        .expect("o serviço exige o ffmpeg na máquina");
    assert!(saida.status.success(), "ffmpeg: {saida:?}");
    saida.stdout
}

/// O ffmpeg que não termina.
struct PreparadorTravado;

#[async_trait]
impl PreparadorMidia for PreparadorTravado {
    async fn video(&self, _dados: Vec<u8>) -> Preparada {
        std::future::pending().await
    }

    async fn voz(&self, _dados: Vec<u8>) -> Result<Voz, ErroPreparo> {
        std::future::pending().await
    }
}

#[tokio::test(start_paused = true)]
async fn preparo_que_passa_do_prazo_de_midia_nao_envia() {
    let ambiente = AmbienteAcoes::novo();
    let acoes = ambiente
        .acoes
        .clone()
        .com_preparador(Arc::new(PreparadorTravado));

    let r = tokio::time::timeout(
        zap_sock::PRAZO_ENVIO_MIDIA + Duration::from_secs(5),
        acoes.enviar_midia(GRUPO, envio("video", "video/mp4", "", b"v")),
    )
    .await;

    assert!(
        matches!(&r, Ok(Err(erro)) if !erro.pode_ter_saido()),
        "o preparo passou do prazo do socket: {r:?}"
    );
    assert!(ambiente.chamadas("subir_midia").is_empty());
    assert!(ambiente.enviadas().is_empty());
}
